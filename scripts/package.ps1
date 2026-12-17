# Build only CLI-Manager, then ship exactly the binary Cargo reported, even for a cache hit.
param(
    [ValidateSet('dev', 'release')]
    [string]$Profile = 'release'
)
$ErrorActionPreference = 'Stop'
$nsis = (Get-Command makensis.exe -ErrorAction SilentlyContinue).Source
if (-not $nsis) {
    $nsis = @(
        "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
        "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe"
    ) | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
}
if (-not $nsis) { throw 'Install NSIS 3 and put makensis.exe on PATH.' }

Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $binary = 'cli-manager'
    $exe = cargo build --locked --bin $binary --profile $Profile --message-format=json-render-diagnostics |
        ForEach-Object {
            $artifact = $_ | ConvertFrom-Json
            if ($artifact.reason -eq 'compiler-artifact' -and $artifact.target.name -ceq $binary -and $artifact.executable) {
                $artifact.executable
            }
        }
    if ($LASTEXITCODE -ne 0 -or -not $exe) { throw 'Cargo did not produce the CLI-Manager executable.' }
    Write-Host ("Cargo: {0:n2}s" -f $timer.Elapsed.TotalSeconds)
    $timer.Restart()
    $version = (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
    if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Missing or invalid CLI-Manager version resource.' }

    $out = (New-Item -ItemType Directory -Force -Path 'target/dist').FullName
    $name = "CLI-Manager_${version}_x64"
    $portableName = "CLI-Manager-V${version}-Windows-x64"
    $defines = @()
    $compression = 'Optimal'
    if ($Profile -eq 'dev') {
        $name += '-dev'
        $portableName += '-dev'
        $defines += '/DDEV'
        $compression = 'Fastest'
    }
    $installer = Join-Path $out "$name-setup.exe"
    $portable = Join-Path $out "$portableName-portable.zip"
    $notices = Join-Path (Split-Path -Parent $exe) 'THIRD-PARTY-NOTICES.txt'
    python -X utf8 packaging/notices.py $notices $exe $version
    if ($LASTEXITCODE -ne 0) { throw 'Could not verify payload or collect third-party licenses.' }

    & $nsis '/V2' '/INPUTCHARSET' 'UTF8' "/DVERSION=$version" "/DOUTPUT=$installer" `
        "/DEXE=$exe" "/DNOTICES=$notices" @defines 'packaging/windows.nsi'
    if ($LASTEXITCODE -ne 0) { throw 'NSIS packaging failed.' }
    Compress-Archive -LiteralPath $exe, $notices -DestinationPath $portable -CompressionLevel $compression -Force
    Write-Host ("Packaging: {0:n2}s" -f $timer.Elapsed.TotalSeconds)
    Get-FileHash -LiteralPath $installer, $portable -Algorithm SHA256 | Format-List Hash, Path
} finally {
    Pop-Location
}
