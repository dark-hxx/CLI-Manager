import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const helper = fileURLToPath(new URL('../src-tauri/installer/cleanup.ps1', import.meta.url));
const windowsOnly = { skip: process.platform !== 'win32' };

// Run the real cleanup functions against deterministic process/Win32 replies.
// Every process operation is mocked: no installed application is contacted.
function scenario(body) {
  const script = String.raw`
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = New-Object Text.UTF8Encoding($false)
Add-Type 'public static class InstallerProcessPath {
  public static string Path = @"C:\fixture\cli-manager.exe";
  public static string Read(int id) { return Path; }
}'
function Add-Type { param($TypeDefinition) }
. '${helper.replaceAll("'", "''")}' -InstallDirectory 'C:\fixture'
$script:Exited = $false
$script:MetadataThrows = $false
$script:ThreadCount = 2
$script:CimUnavailable = $false
$script:Killed = 0
$script:Closed = 0
$script:CloseRace = $false
$script:WaitRace = $false
$script:KillDenied = $false
$script:KillRace = $false
$script:KillTimeout = $false
$script:CurrentStamp = [datetime]'2026-12-03T01:00:00Z'
$script:OriginalStamp = $script:CurrentStamp
$script:Current = [pscustomobject]@{ Id = 61000 }
$script:Current | Add-Member ScriptProperty HasExited {
  if ($script:MetadataThrows) { throw 'process metadata unavailable' }
  $script:Exited
}
$script:Current | Add-Member ScriptProperty StartTime {
  $script:CurrentStamp
}
$script:Current | Add-Member ScriptMethod Kill {
  if ($script:KillRace) { $script:Exited = $true; throw 'process already exited' }
  if ($script:KillDenied) { throw 'access denied to running process' }
  $script:Killed++
  if (-not $script:KillTimeout) { $script:Exited = $true }
}
$script:Current | Add-Member ScriptMethod WaitForExit {
  param($timeout)
  if ($script:WaitRace) { $script:Exited = $true; throw 'process exited while waiting' }
  $script:Exited
}
$script:Current | Add-Member ScriptMethod CloseMainWindow {
  $script:Closed++
  if ($script:CloseRace) { $script:Exited = $true; throw 'window already gone' }
  $false
}
$original = [pscustomobject]@{ Id = 61000; StartTime = $script:OriginalStamp }
$original | Add-Member ScriptProperty HasExited {
  if ($script:MetadataThrows) { throw 'process metadata unavailable' }
  $script:Exited
}
function Get-Process { param($Id, $Name, $ErrorAction) $script:Current }
function Get-CimInstance { param($ClassName, $Filter, $OperationTimeoutSec, $ErrorAction)
  if ($script:CimUnavailable) { throw 'CIM unavailable' }
  [pscustomobject]@{ ThreadCount = $script:ThreadCount }
}
function Request-DaemonShutdown { param($InfoFile, $ExecutablePath, $IsWeb) }
${body}
`;
  const result = spawnSync('powershell.exe', ['-NoLogo', '-NoProfile', '-NonInteractive',
    '-EncodedCommand', Buffer.from(script, 'utf16le').toString('base64')],
  { encoding: 'utf8', windowsHide: true, timeout: 15000 });
  assert.equal(result.status, 0, result.stdout + result.stderr);
  return result.stdout;
}

test('cleanup accepts natural exit between identity recheck and Kill even if PID is still enumerable', windowsOnly, () => {
  scenario(String.raw`
$script:KillRace = $true
Stop-VerifiedProcess $original @('C:\fixture\cli-manager.exe')
if ($script:Killed -ne 0) { throw 'must not kill an exited identity' }
`);
});

test('cleanup accepts a zero-thread retained object when process metadata is unavailable', windowsOnly, () => {
  scenario(String.raw`
$script:MetadataThrows = $true
$script:KillRace = $true
$script:ThreadCount = 0
Stop-VerifiedProcess $original @('C:\fixture\cli-manager.exe')
if ($script:Killed -ne 0) { throw 'must not kill a zero-thread object' }
`);
});

test('cleanup tolerates a window disappearing while CloseMainWindow is called', windowsOnly, () => {
  scenario(String.raw`
$script:CloseRace = $true
$script:Enumerations = 0
function Get-InstalledProcesses { param($ExecutablePaths)
  $script:Enumerations++
  if ($script:Enumerations -eq 1) { $script:Current }
}
Invoke-InstallationCleanup
if ($script:Closed -ne 1 -or $script:Killed -ne 0) { throw 'unexpected stop sequence' }
`);
});

test('cleanup still force-stops the exact live process when closing only hides it to tray', windowsOnly, () => {
  scenario(String.raw`
$script:Enumerations = 0
function Get-InstalledProcesses { param($ExecutablePaths)
  $script:Enumerations++
  if ($script:Enumerations -eq 1) { $script:Current }
}
Invoke-InstallationCleanup
if ($script:Closed -ne 1 -or $script:Killed -ne 1) { throw 'tray process was not stopped' }
`);
});

test('cleanup tolerates natural exit while waiting for the main window to close', windowsOnly, () => {
  scenario(String.raw`
$script:WaitRace = $true
$script:Enumerations = 0
function Get-InstalledProcesses { param($ExecutablePaths)
  $script:Enumerations++
  if ($script:Enumerations -eq 1) { $script:Current }
}
Invoke-InstallationCleanup
if ($script:Killed -ne 0) { throw 'exited window should not be killed' }
`);
});

test('final enumeration ignores exited process objects even when their image path is still readable', windowsOnly, () => {
  scenario(String.raw`
$script:Exited = $true
if (@(Get-InstalledProcesses @('C:\fixture\cli-manager.exe')).Count -ne 0) {
  throw 'retained object was reported as a running process'
}
`);
});

test('cleanup never kills a recycled PID or a different installation', windowsOnly, () => {
  scenario(String.raw`
$script:CurrentStamp = $script:OriginalStamp.AddSeconds(1)
Stop-VerifiedProcess $original @('C:\fixture\cli-manager.exe')
$script:CurrentStamp = $script:OriginalStamp
[InstallerProcessPath]::Path = 'C:\other\cli-manager.exe'
Stop-VerifiedProcess $original @('C:\fixture\cli-manager.exe')
if ($script:Killed -ne 0) { throw 'unrelated process was killed' }
`);
});

test('cleanup preserves real access-denied and wait-timeout failures for a still-live process', windowsOnly, () => {
  scenario(String.raw`
foreach ($kind in @('denied', 'timeout')) {
  $script:KillDenied = $kind -eq 'denied'
  $script:KillTimeout = $kind -eq 'timeout'
  $failed = $false
  try { Stop-VerifiedProcess $original @('C:\fixture\cli-manager.exe') }
  catch { $failed = $true }
  if (-not $failed) { throw "live process failure was swallowed: $kind" }
}
`);
});

test('cleanup does not interpret unavailable process and CIM metadata as successful exit', windowsOnly, () => {
  scenario(String.raw`
$script:MetadataThrows = $true
$script:CimUnavailable = $true
$script:KillDenied = $true
$failed = $false
try { Stop-VerifiedProcess $original @('C:\fixture\cli-manager.exe') }
catch { $failed = $true }
if (-not $failed) { throw 'unknown liveness must not allow file replacement' }
`);
});
