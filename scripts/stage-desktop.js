#!/usr/bin/env node
'use strict';
/*
 * Prepares the files the desktop app (Tauri, folder desktop/) bundles:
 *   desktop/app/       server.js, lib/, public/, package.json, CHANGELOG.md + production node_modules
 *   desktop/binaries/  node-<target-triple>[.exe]  (Node runtime that runs server.js)
 *
 *   node scripts/stage-desktop.js [--target <rust-target-triple>] [--node <path to node binary>]
 *
 * Without --node the Node binary running this script is used (fine for local builds).
 * CI passes the Node binary downloaded for each target (e.g. macOS arm64 and x64).
 */
const fs = require('fs');
const path = require('path');
const { execSync, execFileSync } = require('child_process');

const root = path.join(__dirname, '..');
const desk = path.join(root, 'desktop');
const arg = (name) => { const i = process.argv.indexOf(name); return i > 0 ? process.argv[i + 1] : undefined; };

let target = arg('--target');
if (!target) {
  const out = execFileSync('rustc', ['-vV'], { encoding: 'utf8' });
  target = /host:\s*(\S+)/.exec(out)[1];
}
const nodeBin = path.resolve(arg('--node') || process.execPath);
const exe = target.includes('windows') ? '.exe' : '';

// 1. app files
const app = path.join(desk, 'app');
fs.rmSync(app, { recursive: true, force: true });
fs.mkdirSync(app, { recursive: true });
for (const f of ['server.js', 'CHANGELOG.md']) fs.copyFileSync(path.join(root, f), path.join(app, f));
for (const d of ['lib', 'public']) fs.cpSync(path.join(root, d), path.join(app, d), { recursive: true });
const pkg = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
delete pkg.devDependencies;
delete pkg.scripts;
delete pkg.bin;
fs.writeFileSync(path.join(app, 'package.json'), JSON.stringify(pkg, null, 2) + '\n');
if (fs.existsSync(path.join(root, 'package-lock.json'))) fs.copyFileSync(path.join(root, 'package-lock.json'), path.join(app, 'package-lock.json'));
execSync('npm install --omit=dev --no-audit --no-fund --ignore-scripts', { cwd: app, stdio: 'inherit' });
fs.rmSync(path.join(app, 'package-lock.json'), { force: true });

// 2. node runtime as a Tauri sidecar
const bins = path.join(desk, 'binaries');
fs.mkdirSync(bins, { recursive: true });
const dest = path.join(bins, `node-${target}${exe}`);
fs.copyFileSync(nodeBin, dest);
if (!exe) fs.chmodSync(dest, 0o755);

const size = (p) => { let n = 0; for (const e of fs.readdirSync(p, { withFileTypes: true })) { const q = path.join(p, e.name); n += e.isDirectory() ? size(q) : fs.statSync(q).size; } return n; };
console.log(`desktop/app: ${(size(app) / 1048576).toFixed(1)} MB, ${path.relative(root, dest)}: ${(fs.statSync(dest).size / 1048576).toFixed(1)} MB (Node ${execFileSync(dest, ['-v'], { encoding: 'utf8' }).trim()})`);
