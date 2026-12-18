#!/usr/bin/env node
'use strict';
/*
 * Runs the JS importers (lib/importers.js) on the fixtures in cli/tests/fixtures/importers and writes
 * the expected output next to them, under expected/. The Rust test cli/tests/importers.rs compares
 * ringan::importers against these files.
 *
 *   text/<file>     -> parseText(content)               -> expected/text/<file>.json
 *   folders/<dir>/  -> filesToCollections(all files)    -> expected/folders/<dir>.json
 *
 * Each expected file is { collections, brunoJson } (brunoJson = toBrunoJson of every collection)
 * or { error } when the importer throws.
 *
 * Usage (from the repo root or anywhere): node cli/tests/parity/dump-importers.js
 */
const fs = require('fs');
const path = require('path');

const repo = path.resolve(__dirname, '..', '..', '..');
const imp = require(path.join(repo, 'lib', 'importers.js'));
const fixtures = path.resolve(__dirname, '..', 'fixtures', 'importers');

function run(fn) {
  try {
    const collections = fn();
    return { collections, brunoJson: collections.map((c) => imp.toBrunoJson(c)) };
  } catch (e) {
    return { error: e.message };
  }
}

function walk(dir, base = '') {
  const out = [];
  for (const name of fs.readdirSync(dir)) {
    const full = path.join(dir, name);
    const rel = base ? `${base}/${name}` : name;
    if (fs.statSync(full).isDirectory()) out.push(...walk(full, rel));
    else out.push(rel);
  }
  return out;
}
const byteSort = (a, b) => (Buffer.compare(Buffer.from(a), Buffer.from(b)));

function write(rel, data) {
  const p = path.join(fixtures, 'expected', rel);
  fs.mkdirSync(path.dirname(p), { recursive: true });
  fs.writeFileSync(p, JSON.stringify(data, null, 2) + '\n');
}

let n = 0;
for (const name of fs.readdirSync(path.join(fixtures, 'text')).sort(byteSort)) {
  const content = fs.readFileSync(path.join(fixtures, 'text', name), 'utf8');
  write(`text/${name}.json`, run(() => imp.parseText(content)));
  n++;
}
for (const name of fs.readdirSync(path.join(fixtures, 'folders')).sort(byteSort)) {
  const dir = path.join(fixtures, 'folders', name);
  if (!fs.statSync(dir).isDirectory()) continue;
  const files = walk(dir).sort(byteSort).map((rel) => ({ path: rel, content: fs.readFileSync(path.join(dir, rel), 'utf8') }));
  write(`folders/${name}.json`, run(() => imp.filesToCollections(files)));
  n++;
}
console.log(`wrote ${n} expected files to ${path.join(fixtures, 'expected')}`);
