param(
    [Parameter(Mandatory = $true)][string]$InstallDirectory,
    [string]$DiscoveryDirectory = (Join-Path $env:USERPROFILE '.cli-manager'),
    [ValidateSet('install', 'uninstall')][string]$Phase = 'install',
    [string]$LogPath
)

$ErrorActionPreference = 'Stop'
$script:CleanupStage = 'bootstrap'

function Write-CleanupDiagnostic([string]$Message) {
    $line = '{0:o} phase={1} stage={2} {3}' -f [DateTime]::UtcNow, $Phase, $script:CleanupStage, $Message
    Write-Output $line
    if ($LogPath) {
        try {
            # Keep the preceding attempt when a user retries, without an unbounded log.
            if ((Test-Path -LiteralPath $LogPath) -and (Get-Item -LiteralPath $LogPath).Length -gt 64KB) {
                [IO.File]::Copy($LogPath, "$LogPath.previous", $true)
                [IO.File]::WriteAllText($LogPath, '', (New-Object Text.UTF8Encoding($false)))
            }
            [IO.File]::AppendAllText($LogPath, "$line`r`n", (New-Object Text.UTF8Encoding($false)))
        } catch {
            # Diagnostics must not turn an otherwise safe uninstall into a failure.
            Write-Output 'Cleanup diagnostic file unavailable; see installer details.'
        }
    }
}

function Set-CleanupStage([string]$Stage) {
    $script:CleanupStage = $Stage
    Write-CleanupDiagnostic 'started'
}

function Initialize-InstallerProcessPath {
    Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class InstallerProcessPath {
    [DllImport("kernel32.dll", SetLastError=true)] static extern IntPtr OpenProcess(uint access, bool inherit, int id);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern bool QueryFullProcessImageName(IntPtr process, uint flags, StringBuilder name, ref int size);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    public static string Read(int id) {
        var handle = OpenProcess(0x1000, false, id);
        if (handle == IntPtr.Zero) {
            if (Marshal.GetLastWin32Error() == 87) return "<exited>";
            return null;
        }
        try {
            var name = new StringBuilder(32768);
            int size = name.Capacity;
            return QueryFullProcessImageName(handle, 0, name, ref size) ? name.ToString() : null;
        } finally { CloseHandle(handle); }
    }
}
'@
}

function Test-ProcessExited($Process, [switch]$CheckThreads) {
    try {
        $exited = $Process.HasExited
        if ($exited -eq $true) { return $true }
        if ($exited -eq $false -and -not $CheckThreads) { return $false }
    } catch { }
    try {
        # A retained PID is not proof of a live process. Only absent/zero-thread
        # native state proves exit when the process handle cannot answer.
        $details = Get-CimInstance Win32_Process -Filter "ProcessId=$($Process.Id)" -OperationTimeoutSec 2
        return (-not $details -or ($null -ne $details.ThreadCount -and $details.ThreadCount -eq 0))
    } catch { return $false }
}

function Get-InstalledProcesses([string[]]$ExecutablePaths) {
    # An inaccessible process path is never guessed from its name.
    $names = @($ExecutablePaths | ForEach-Object { [IO.Path]::GetFileNameWithoutExtension($_) } | Select-Object -Unique)
    @(Get-Process -Name $names -ErrorAction SilentlyContinue | ForEach-Object {
        $candidate = $_
        if (Test-ProcessExited $candidate) { return }
        $processPath = [InstallerProcessPath]::Read($candidate.Id)
        if ($processPath -eq '<exited>') { return }
        if (-not $processPath) {
            # Windows can retain terminated process objects while other handles
            # reference them. They have no threads and cannot hold image files.
            if (Test-ProcessExited $candidate -CheckThreads) { return }
            if (Get-Process -Id $candidate.Id -ErrorAction SilentlyContinue) {
                throw "Cannot verify executable path for PID $($candidate.Id). Close the application or retry with administrator permissions."
            }
        } elseif ($ExecutablePaths -contains [IO.Path]::GetFullPath($processPath)) { $candidate }
    })
}

function Stop-VerifiedProcess($Process, [string[]]$ExecutablePaths) {
    # Re-open the process and compare both identity and path immediately before
    # termination so a recycled PID cannot target another installation.
    try {
        $current = Get-Process -Id $Process.Id -ErrorAction Stop
        if (Test-ProcessExited $current) { return }
        if ($current.StartTime -eq $Process.StartTime -and
            $ExecutablePaths -contains [IO.Path]::GetFullPath([InstallerProcessPath]::Read($current.Id))) {
            $current.Kill()
            if (-not $current.WaitForExit(2000)) { throw 'Process did not exit.' }
        }
    } catch {
        if (-not (Test-ProcessExited $Process -CheckThreads)) { throw }
    }
}

function Request-DaemonShutdown([string]$InfoFile, [string]$ExecutablePath, [bool]$IsWeb) {
    if (-not (Test-Path -LiteralPath $InfoFile)) { return }
    $client = $null
    try {
        $info = Get-Content -LiteralPath $InfoFile -Raw | ConvertFrom-Json
        $owner = Get-Process -Id ([int]$info.pid) -ErrorAction Stop
        if ([IO.Path]::GetFullPath([InstallerProcessPath]::Read($owner.Id)) -ine $ExecutablePath) { return }
        $client = New-Object Net.Sockets.TcpClient
        $connect = $client.BeginConnect('127.0.0.1', [int]$info.port, $null, $null)
        try {
            if (-not $connect.AsyncWaitHandle.WaitOne(500)) { return }
            $client.EndConnect($connect)
        } finally { $connect.AsyncWaitHandle.Close() }
        $stream = $client.GetStream()
        $stream.ReadTimeout = 700
        $stream.WriteTimeout = 700
        $writer = New-Object IO.StreamWriter($stream, (New-Object Text.UTF8Encoding($false)))
        $writer.AutoFlush = $true
        $reader = New-Object IO.StreamReader($stream)
        $auth = @{ type = 'auth'; token = $info.token; client_version = '1.3.9' }
        if ($IsWeb) { $auth.protocol_version = [int]$info.protocolVersion }
        $writer.WriteLine(($auth | ConvertTo-Json -Compress))
        if (-not $IsWeb) {
            $response = $reader.ReadLine() | ConvertFrom-Json
            if ($response.type -ne 'auth_ok') { return }
            # Existing PTY protocol only exits when sessions and routing stop.
            $writer.WriteLine('{"type":"close_all","id":1}')
            $writer.WriteLine('{"type":"routing_stop","id":2}')
        }
        $writer.WriteLine('{"type":"shutdown","id":3}')
        # Keep the socket alive until acknowledgement, EOF, or bounded timeout.
        for ($i = 0; $i -lt 4; $i++) {
            $line = $reader.ReadLine()
            if (-not $line -or $IsWeb) { break }
            if (($line | ConvertFrom-Json).id -eq 3) { break }
        }
    } catch {
        # Missing/stale discovery and unresponsive old protocols fall back to
        # verified executable paths. Never log discovery contents or tokens.
        Write-CleanupDiagnostic 'graceful shutdown unavailable; checking installed process paths'
    } finally {
        if ($client) { $client.Dispose() }
    }
}

function Invoke-InstallationCleanup {
    Set-CleanupStage 'validate-directory'
    $installRoot = [IO.Path]::GetFullPath($InstallDirectory).TrimEnd('\', '/')
    if (-not [IO.Path]::IsPathRooted($InstallDirectory) -or
        $installRoot -eq [IO.Path]::GetPathRoot($installRoot).TrimEnd('\', '/') -or
        $installRoot -eq [IO.Path]::GetFullPath($env:USERPROFILE).TrimEnd('\', '/')) {
        throw 'Invalid installation directory.'
    }
    $mainPath = Join-Path $installRoot 'cli-manager.exe'
    $webPath = Join-Path $installRoot 'cli-manager-web-daemon.exe'
    $ptyPath = Join-Path $installRoot 'cli-manager-daemon.exe'
    $paths = @($mainPath, $webPath, $ptyPath,
        (Join-Path $installRoot 'cli-manager-codex-proxy.exe'),
        (Join-Path $installRoot 'resources\conpty\OpenConsole.exe'),
        (Join-Path $installRoot 'resources\conpty\x64\OpenConsole.exe'),
        (Join-Path $installRoot 'resources\conpty\x86\OpenConsole.exe'),
        (Join-Path $installRoot 'resources\conpty\arm64\OpenConsole.exe'))

    # Stop the UI first so its reconnect loop cannot respawn a daemon while
    # files are being replaced. CloseMainWindow may only minimize to tray.
    Set-CleanupStage 'close-main'
    $mainProcesses = @(Get-InstalledProcesses @($mainPath))
    foreach ($process in $mainProcesses) {
        try {
            if (Test-ProcessExited $process) { continue }
            [void]$process.CloseMainWindow()
            if (-not $process.WaitForExit(1500)) { Stop-VerifiedProcess $process @($mainPath) }
        } catch {
            if (-not (Test-ProcessExited $process -CheckThreads)) { throw }
        }
    }
    Set-CleanupStage 'shutdown-web-daemon'
    Request-DaemonShutdown (Join-Path $DiscoveryDirectory 'web-daemon.json') $webPath $true
    Set-CleanupStage 'shutdown-pty-daemon'
    Request-DaemonShutdown (Join-Path $DiscoveryDirectory 'daemon.json') $ptyPath $false

    Set-CleanupStage 'wait-process-exit'
    $deadline = [DateTime]::UtcNow.AddSeconds(2)
    do {
        $remaining = @(Get-InstalledProcesses $paths)
        if ($remaining.Count -eq 0) { return }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    Set-CleanupStage 'stop-verified-processes'
    foreach ($process in $remaining) { Stop-VerifiedProcess $process $paths }
    Set-CleanupStage 'verify-process-exit'
    if (@(Get-InstalledProcesses $paths).Count -ne 0) {
        throw 'Installed CLI-Manager processes are still running.'
    }
    # User data and discovery files are preserved; their owners manage them.
}

if ($MyInvocation.InvocationName -ne '.') {
    try {
        Write-CleanupDiagnostic 'started'
        Initialize-InstallerProcessPath
        Invoke-InstallationCleanup
        Set-CleanupStage 'complete'
        exit 0
    } catch {
        $message = $_.Exception.Message -replace '[\r\n]', ' '
        if ($message.Length -gt 512) { $message = $message.Substring(0, 512) }
        Write-CleanupDiagnostic "failed: $message"
        [Console]::Error.WriteLine("CLI-Manager installation cleanup failed at ${script:CleanupStage}: $message")
        exit 1
    }
}
