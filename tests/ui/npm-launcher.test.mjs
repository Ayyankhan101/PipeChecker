import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, symlinkSync } from 'node:fs';
import { connect } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import test from 'node:test';
import { bin } from './harness.mjs';

test('SIGTERM to the npm launcher closes the GUI port', {
  skip: process.platform === 'win32' && 'requires POSIX signal delivery',
  timeout: 15_000,
}, async (t) => {
  assert.ok(bin, 'run cargo build before testing the npm launcher');
  const dir = mkdtempSync(join(tmpdir(), 'pc-npm-launcher-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));

  const launcher = join(dir, 'bin', 'pipechecker.js');
  const npmDir = join(dir, 'npm');
  mkdirSync(join(dir, 'bin'));
  mkdirSync(npmDir);
  copyFileSync(new URL('../../bin/pipechecker.js', import.meta.url), launcher);
  symlinkSync(bin, join(npmDir, `pipechecker-${process.platform}-${process.arch}`));

  const child = spawn(process.execPath, [launcher, 'gui', '--port', '0', '--no-open', '--dir', dir], {
    detached: true,
    stdio: ['ignore', 'pipe', 'inherit'],
    env: { ...process.env, HOME: dir, USERPROFILE: dir },
  });
  t.after(() => {
    // Clean up the whole test process group even if the launcher left its child behind.
    if (!child.pid) return;
    try {
      process.kill(-child.pid, 'SIGKILL');
    } catch (error) {
      if (error.code !== 'ESRCH') throw error;
    }
  });

  let port;
  const output = createInterface({ input: child.stdout });
  for await (const line of output) {
    const address = /http:\/\/127\.0\.0\.1:(\d+)/.exec(line);
    if (address) {
      port = Number(address[1]);
      break;
    }
  }
  assert.ok(port, 'the GUI server must announce a port');
  const response = await fetch(`http://127.0.0.1:${port}`, { signal: t.signal });
  assert.equal(response.status, 200);
  await response.body.cancel();

  const exited = once(child, 'exit', { signal: t.signal });
  assert.ok(child.kill('SIGTERM'));
  assert.deepEqual(await exited, [null, 'SIGTERM']);

  const probe = connect({ host: '127.0.0.1', port });
  try {
    await assert.rejects(once(probe, 'connect', { signal: t.signal }), { code: 'ECONNREFUSED' });
  } finally {
    probe.destroy();
  }
});
