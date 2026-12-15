# Run the pinned project CLI without changing the user's active NVM version.
$ErrorActionPreference = 'Stop'
$originalPath = $env:Path
$minimum = [version]'18.17.0'
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    $node = Get-Command node.exe -ErrorAction SilentlyContinue
    if (-not $node -or [version](node.exe -v).TrimStart('v') -lt $minimum) {
        $runtime = if ($env:NVM_HOME) {
            Get-ChildItem -LiteralPath $env:NVM_HOME -Directory -Filter 'v*' |
                Where-Object {
                    $_.Name -match '^v\d+\.\d+\.\d+$' -and
                    [version]$_.Name.Substring(1) -ge $minimum -and
                    (Test-Path -LiteralPath (Join-Path $_.FullName 'npm.cmd'))
                } |
                Sort-Object { [version]$_.Name.Substring(1) } -Descending |
                Select-Object -First 1
        }
        if (-not $runtime) { throw 'mini-trellis requires Node.js >= 18.17 with npm.' }
        $env:Path = "$($runtime.FullName);$originalPath"
    }

    npm.cmd exec --yes --prefer-offline --ignore-scripts --package=mini-trellis@0.4.6 -- mini-trellis @args
    exit $LASTEXITCODE
} finally {
    $env:Path = $originalPath
    Pop-Location
}
