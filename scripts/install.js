#!/usr/bin/env node

const fs = require('fs');
const path = require('path');
const https = require('https');
const { execSync } = require('child_process');

const REPO = 'Ayyankhan101/PipeChecker';
const VERSION = require('../package.json').version.replace(/^v/, '');

function getBinaryName() {
  const platform = process.platform;
  const arch = process.arch;

  if (platform === 'win32') {
    return `pipechecker-${arch}.exe`;
  }
  return `pipechecker-${platform}-${arch}`;
}

function getReleaseAssetName() {
  const platform = process.platform;
  const arch = process.arch;

  if (platform === 'win32') {
    return `pipechecker-${arch}.exe`;
  }
  return `pipechecker-${platform}-${arch}`;
}

function download(url, dest, redirects = 5) {
  return new Promise((resolve, reject) => {
    https.get(url, (res) => {
      if ([301, 302, 303, 307, 308].includes(res.statusCode) && res.headers.location && redirects > 0) {
        res.resume();
        return resolve(download(res.headers.location, dest, redirects - 1));
      }
      if (res.statusCode !== 200) {
        res.resume();
        return reject(new Error(`HTTP ${res.statusCode}`));
      }
      const file = fs.createWriteStream(dest);
      res.pipe(file);
      file.on('finish', () => file.close(resolve));
      file.on('error', reject);
    }).on('error', reject);
  });
}

async function install() {
  const binaryName = getBinaryName();
  const assetName = getReleaseAssetName();
  const npmDir = path.join(__dirname, '..', 'npm');
  const binaryPath = path.join(npmDir, binaryName);

  // Check if binary already exists
  if (fs.existsSync(binaryPath)) {
    console.log('✓ Pipechecker binary already installed');
    return;
  }

  if (!fs.existsSync(npmDir)) {
    fs.mkdirSync(npmDir, { recursive: true });
  }

  console.log(`Installing pipechecker v${VERSION}...`);

  const tag = `v${VERSION}`;
  const url = `https://github.com/${REPO}/releases/download/${tag}/${assetName}`;

  try {
    await download(url, binaryPath);
    fs.chmodSync(binaryPath, 0o755);
    console.log('✓ Pipechecker installed successfully');
  } catch (error) {
    try { fs.unlinkSync(binaryPath); } catch (e) { /* nothing was written */ }
    console.error(`Failed to download binary from ${url} (${error.message})`);
    console.error('Falling back to building from source...');

    try {
      const root = path.join(__dirname, '..', 'cargo-root');
      execSync(`cargo install pipechecker --version ${VERSION} --root "${root}"`, { stdio: 'inherit' });
      const sourceBinary = path.join(root, 'bin', process.platform === 'win32' ? 'pipechecker.exe' : 'pipechecker');
      fs.copyFileSync(sourceBinary, binaryPath);
      fs.chmodSync(binaryPath, 0o755);
      console.log('✓ Pipechecker installed from source');
    } catch (buildError) {
      console.error('Failed to build from source. Please ensure Rust is installed.');
      console.error('Visit https://rustup.rs to install Rust');
      process.exit(1);
    }
  }
}

install();
