# Build only CLI-Manager, then ship exactly the binary Cargo reported, even for a cache hit.
param(
    [ValidateSet('dev', 'release')]
    [string]$Profile = 'release'
)
$ErrorActionPreference = 'Stop'

function Remove-OldReleases([string]$Directory, [version]$Current) {
    # Never recurse or follow a redirected build directory.
    $dist = Get-Item -LiteralPath $Directory
    if (($dist.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        ($dist.Parent.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Refusing to prune a redirected target/dist.'
    }
    $packages = @{}
    foreach ($file in Get-ChildItem -LiteralPath $dist.FullName -File) {
        if (($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            ($file.Name -cnotmatch '^CLI-Manager_(?<version>\d+\.\d+\.\d+)_x64-setup\.exe$' -and
             $file.Name -cnotmatch '^CLI-Manager-V(?<version>\d+\.\d+\.\d+)-Windows-x64-portable\.zip$')) {
            continue
        }
        $packages[$Matches.version] += @($file)
    }
    $versions = @($packages.Keys | Sort-Object { [version]$_ } -Descending)
    if ($versions.Count -le 2) { return }
    if ([version]$versions[0] -ne $Current -or $packages[$versions[1]].Count -ne 2) {
        Write-Warning 'Older build or incomplete rollback pair; skipping cleanup.'
        return
    }
    foreach ($old in $versions | Select-Object -Skip 2) {
        foreach ($file in $packages[$old]) {
            Remove-Item -LiteralPath $file.FullName
            Write-Host "Removed $($file.Name)"
        }
    }
}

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
    $market = Get-Item -LiteralPath 'packaging/marketplace.json'
    if ($market.PSIsContainer -or ($market.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        $market.Length -eq 0) {
        throw 'Expected a non-empty, regular packaging/marketplace.json file.'
    }
    $market = $market.FullName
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
        "/DEXE=$exe" "/DNOTICES=$notices" "/DMARKET=$market" @defines 'packaging/windows.nsi'
    if ($LASTEXITCODE -ne 0) { throw 'NSIS packaging failed.' }
    Compress-Archive -LiteralPath $exe, $notices, $market -DestinationPath $portable -CompressionLevel $compression -Force
    if ((Get-Item -LiteralPath $installer).VersionInfo.ProductVersion -ne $version) {
        throw 'Installer version does not match the executable.'
    }
    python -X utf8 packaging/verify.py $installer $portable $exe $notices $market
    if ($LASTEXITCODE -ne 0) { throw 'Package verification failed; older releases retained.' }
    Write-Host ("Packaging: {0:n2}s" -f $timer.Elapsed.TotalSeconds)
    Get-FileHash -LiteralPath $installer, $portable -Algorithm SHA256 | Format-List Hash, Path
    if ($Profile -eq 'release') { Remove-OldReleases $out $version }
} finally {
    Pop-Location
}
