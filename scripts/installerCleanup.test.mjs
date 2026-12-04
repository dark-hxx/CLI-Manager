import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const helper = fileURLToPath(new URL('../src-tauri/installer/cleanup.ps1', import.meta.url));
const windowsOnly = { skip: process.platform !== 'win32' };
const executableNames = ['cli-manager.exe', 'cli-manager-web-daemon.exe', 'cli-manager-daemon.exe', 'cli-manager-codex-proxy.exe'];

async function fixture(t) {
  const root = await mkdtemp(path.join(os.tmpdir(), 'cli-manager-cleanup-'));
  const install = path.join(root, 'installed app');
  const other = path.join(root, 'other app');
  const discovery = path.join(root, 'discovery');
  await Promise.all([install, other, discovery].map(dir => mkdir(dir)));
  const children = [];
  t.after(async () => {
    for (const child of children) {
      if (child.exitCode === null && child.signalCode === null) {
        const exited = new Promise(resolve => child.once('exit', resolve));
        child.kill();
        await exited;
      }
    }
    // Delete only this test's generated absolute temp root, never an install path.
    assert.equal(path.dirname(path.resolve(root)), path.resolve(os.tmpdir()));
    assert.ok(path.basename(root).startsWith('cli-manager-cleanup-'));
    await rm(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
  });
  async function start(dir, name) {
    const target = path.join(dir, name);
    await mkdir(path.dirname(target), { recursive: true });
    await copyFile(path.join(process.env.SystemRoot, 'System32', 'ping.exe'), target);
    const child = spawn(target, ['-t', '127.0.0.1'], { windowsHide: true, stdio: 'ignore' });
    children.push(child);
    await new Promise((resolve, reject) => { child.once('spawn', resolve); child.once('error', reject); });
    return child;
  }
  return { root, install, other, discovery, start };
}

function cleanup(install, discovery, extraArgs = []) {
  return new Promise((resolve, reject) => {
    const child = spawn('powershell.exe', ['-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
      '-File', helper, '-InstallDirectory', install, '-DiscoveryDirectory', discovery, ...extraArgs], { windowsHide: true });
    let output = '';
    child.stdout.on('data', data => { output += data; });
    child.stderr.on('data', data => { output += data; });
    child.once('error', reject);
    child.once('exit', code => resolve({ code, output }));
  });
}

test('cleanup stops only exact installed paths, tolerates missing discovery, and is repeatable', windowsOnly, async t => {
  const f = await fixture(t);
  const targets = await Promise.all([...executableNames,
    'resources/conpty/OpenConsole.exe', 'resources/conpty/x64/OpenConsole.exe',
    'resources/conpty/x86/OpenConsole.exe', 'resources/conpty/arm64/OpenConsole.exe',
  ].map(name => f.start(f.install, name)));
  const unrelated = await f.start(f.other, 'cli-manager-web-daemon.exe');
  const otherConsole = await f.start(f.other, 'resources/conpty/x64/OpenConsole.exe');
  const result = await cleanup(f.install, f.discovery);
  assert.equal(result.code, 0, result.output);
  for (const target of targets) assert.notEqual(target.exitCode ?? target.signalCode, null);
  assert.equal(unrelated.exitCode, null);
  assert.equal(unrelated.signalCode, null);
  assert.equal(otherConsole.exitCode, null);
  assert.equal(otherConsole.signalCode, null);
  assert.equal((await cleanup(f.install, f.discovery)).code, 0);
});

test('cleanup sends authenticated graceful Web and PTY shutdown before fallback', windowsOnly, async t => {
  const f = await fixture(t);
  const seen = [];
  for (const web of [true, false]) {
    const owner = await f.start(f.install, web ? 'cli-manager-web-daemon.exe' : 'cli-manager-daemon.exe');
    const server = net.createServer(socket => {
      let pending = '';
      socket.on('error', () => {});
      socket.on('data', data => {
        pending += data;
        while (pending.includes('\n')) {
          const index = pending.indexOf('\n');
          const frame = JSON.parse(pending.slice(0, index));
          pending = pending.slice(index + 1);
          seen.push([web, frame.type]);
          if (frame.type === 'auth') {
            assert.equal(frame.token, 'isolated-test-token');
            if (web) assert.equal(frame.protocol_version, 7);
            else socket.write('{"type":"auth_ok"}\n');
          } else {
            socket.write(JSON.stringify({ type: 'ok', id: frame.id }) + '\n');
            if (frame.type === 'shutdown') owner.kill();
          }
        }
      });
    });
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    t.after(() => server.close());
    await writeFile(path.join(f.discovery, web ? 'web-daemon.json' : 'daemon.json'), JSON.stringify({
      pid: owner.pid, port: server.address().port, token: 'isolated-test-token', protocolVersion: 7,
    }));
  }
  const result = await cleanup(f.install, f.discovery);
  assert.equal(result.code, 0, result.output);
  assert.deepEqual(seen, [[true, 'auth'], [true, 'shutdown'], [false, 'auth'], [false, 'close_all'], [false, 'routing_stop'], [false, 'shutdown']]);
  assert.ok(!result.output.includes('isolated-test-token'));
});

test('discovery for a different installation is never contacted', windowsOnly, async t => {
  const f = await fixture(t);
  const other = await f.start(f.other, 'cli-manager-web-daemon.exe');
  let contacted = false;
  const server = net.createServer(socket => { contacted = true; socket.destroy(); });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => server.close());
  await writeFile(path.join(f.discovery, 'web-daemon.json'), JSON.stringify({
    pid: other.pid, port: server.address().port, token: 'unused', protocolVersion: 7,
  }));
  assert.equal((await cleanup(f.install, f.discovery)).code, 0);
  assert.equal(contacted, false);
  assert.equal(other.exitCode, null);
});

test('drive root is rejected', windowsOnly, async t => {
  const f = await fixture(t);
  assert.notEqual((await cleanup(path.parse(f.install).root, f.discovery)).code, 0);
});

test('diagnostics retain the failed stage when the next cleanup succeeds without leaking discovery tokens', windowsOnly, async t => {
  const f = await fixture(t);
  const logPath = path.join(f.root, 'cleanup.log');
  const args = ['-Phase', 'uninstall', '-LogPath', logPath];
  assert.notEqual((await cleanup(path.parse(f.install).root, f.discovery, args)).code, 0);
  await writeFile(path.join(f.discovery, 'daemon.json'), '{"token":"private-test-token"');
  assert.equal((await cleanup(f.install, f.discovery, args)).code, 0);
  const bytes = await readFile(logPath);
  const log = bytes.toString('utf8');
  assert.match(log, /phase=uninstall stage=validate-directory failed:/);
  assert.match(log, /phase=uninstall stage=shutdown-pty-daemon graceful shutdown unavailable/);
  assert.match(log, /phase=uninstall stage=complete started/);
  assert.ok(!log.includes('private-test-token'));
  assert.notEqual(bytes.subarray(0, 3).toString('hex'), 'efbbbf');
});

test('diagnostic rotation is bounded and unavailable diagnostic output does not block cleanup', windowsOnly, async t => {
  const f = await fixture(t);
  const logPath = path.join(f.root, 'cleanup.log');
  await writeFile(logPath, 'x'.repeat(64 * 1024 + 1));
  assert.equal((await cleanup(f.install, f.discovery, ['-LogPath', logPath])).code, 0);
  assert.equal((await readFile(`${logPath}.previous`)).length, 64 * 1024 + 1);
  assert.ok((await readFile(logPath)).length < 64 * 1024);
  const result = await cleanup(f.install, f.discovery, ['-LogPath', f.root]);
  assert.equal(result.code, 0, result.output);
  assert.match(result.output, /diagnostic file unavailable/);
});

test('NSIS compiles both embedded lifecycle hooks', windowsOnly, async t => {
  const compiler = path.join(process.env.LOCALAPPDATA, 'tauri', 'NSIS', 'makensis.exe');
  if (!existsSync(compiler)) { t.skip('Tauri NSIS compiler not installed'); return; }
  const f = await fixture(t);
  const hooks = fileURLToPath(new URL('../src-tauri/installer/hooks.nsh', import.meta.url));
  const source = path.join(f.root, 'test.nsi');
  await writeFile(source, `Unicode true
!include LogicLib.nsh
!macro CheckIfAppIsRunning executableName productName
!error "Unscoped process termination must be replaced"
!macroend
!include "${hooks}"
Name "Cleanup hook compile test"
InstallDir "${f.install}"
OutFile "${path.join(f.root, 'compile-only.exe')}"
RequestExecutionLevel user
Section
!insertmacro NSIS_HOOK_PREINSTALL
!insertmacro CheckIfAppIsRunning "cli-manager.exe" "CLI-Manager"
WriteUninstaller "$INSTDIR\\uninstall.exe"
SectionEnd
Section "Uninstall"
!insertmacro NSIS_HOOK_PREUNINSTALL
!insertmacro CheckIfAppIsRunning "cli-manager.exe" "CLI-Manager"
SectionEnd
`);
  const result = spawnSync(compiler, ['/V2', source], { encoding: 'utf8', windowsHide: true });
  assert.equal(result.status, 0, result.stdout + result.stderr);
  const executable = path.join(f.root, 'compile-only.exe');
  const run = (exe, args) => spawnSync(exe, args, {
    encoding: 'utf8', windowsHide: true, timeout: 45000,
    env: { ...process.env, TEMP: f.root, TMP: f.root },
  });
  const installed = run(executable, ['/S', `/D=${f.install}`]);
  assert.equal(installed.status, 0, installed.stdout + installed.stderr);
  const target = await f.start(f.install, 'cli-manager-web-daemon.exe');
  const unrelated = await f.start(f.other, 'cli-manager-web-daemon.exe');
  const removed = run(path.join(f.install, 'uninstall.exe'), ['/S']);
  assert.equal(removed.status, 0, removed.stdout + removed.stderr);
  // NSIS launches its copied uninstaller asynchronously. Process termination
  // alone is not evidence that its final verification/logging has finished.
  const deadline = Date.now() + 35000;
  const uninstallLogPath = path.join(f.root, 'CLI-Manager-uninstall-cleanup.log');
  let uninstallLog = '';
  while (Date.now() < deadline) {
    uninstallLog = await readFile(uninstallLogPath, 'utf8').catch(error => {
      if (error.code === 'ENOENT') return '';
      throw error;
    });
    if (/stage=complete started| failed:/.test(uninstallLog)) break;
    await new Promise(resolve => setTimeout(resolve, 100));
  }
  assert.notEqual(target.exitCode ?? target.signalCode, null);
  assert.equal(unrelated.exitCode ?? unrelated.signalCode, null);
  assert.match(await readFile(path.join(f.root, 'CLI-Manager-install-cleanup.log'), 'utf8'), /stage=complete started/);
  assert.match(uninstallLog, /stage=complete started/);
});
