#!/usr/bin/env node
// Launcher: runs the prebuilt binary that ships inside this package (npm/pipechecker-<platform>-<arch>).

const { spawn } = require('child_process');
const fs = require('fs');
const path = require('path');

const name =
  process.platform === 'win32'
    ? `pipechecker-${process.arch}.exe`
    : `pipechecker-${process.platform}-${process.arch}`;
const bin = path.join(__dirname, '..', 'npm', name);

if (!fs.existsSync(bin)) {
  console.error(`pipechecker: no prebuilt binary for ${process.platform}-${process.arch}.`);
  console.error('Build it from source instead:  cargo install pipechecker');
  process.exit(1);
}

const child = spawn(bin, process.argv.slice(2), { stdio: 'inherit' });

// Wait for the native process to exit when a supervisor stops the launcher.
const forwardTermination = () => child.kill('SIGTERM');
if (process.platform !== 'win32') process.on('SIGTERM', forwardTermination);

child.on('error', (err) => {
  console.error(`pipechecker: could not start ${bin}: ${err.message}`);
  process.exit(1);
});

child.on('exit', (code, signal) => {
  process.removeListener('SIGTERM', forwardTermination);
  if (signal) process.kill(process.pid, signal);
  else process.exit(code);
});
