#!/usr/bin/env node
'use strict';
/*
 * Writes the expected outputs of the Node exporters/reporters for every fixture in
 * cli/tests/fixtures/exporters/ into cli/tests/fixtures/exporters/expected/.
 * The Rust tests (cli/tests/exporters.rs) compare their output with these files.
 *
 *   node cli/tests/parity/dump-exporters.js
 *
 * Collections: <name>.json (+ optional <name>.samples.json = last responses per request id).
 * Run summaries: summary-*.json.
 * Random/time-dependent parts are left in the files; the Rust test normalises them
 * (_postman_id, Bruno uid, the docs "dibuat ..." date, the report date).
 */
const fs = require('fs');
const path = require('path');

const repo = path.resolve(__dirname, '..', '..', '..');
const { exportCollection, toOpenApi, FORMATS } = require(path.join(repo, 'lib/exporters'));
const { toHtmlDocs } = require(path.join(repo, 'lib/docs-html'));
const reporters = require(path.join(repo, 'lib/reporters'));
const yaml = require(path.join(repo, 'lib/vendor/js-yaml'));

const dir = path.resolve(__dirname, '..', 'fixtures', 'exporters');
const outDir = path.join(dir, 'expected');
fs.mkdirSync(outDir, { recursive: true });
const write = (name, text) => fs.writeFileSync(path.join(outDir, name), text);
const NOW = Date.UTC(2026, 11, 17, 8, 30, 0);

let n = 0;
for (const file of fs.readdirSync(dir).filter((f) => f.endsWith('.json')).sort()) {
  if (file.endsWith('.samples.json')) continue;
  const name = file.replace(/\.json$/, '');
  const input = JSON.parse(fs.readFileSync(path.join(dir, file), 'utf8'));
  if (name.startsWith('summary-')) {
    write(`${name}.report.json`, reporters.toJson(input));
    write(`${name}.junit.xml`, reporters.toJunit(input));
    write(`${name}.report.html`, reporters.toHtml(input));
    n++;
    continue;
  }
  const meta = {};
  const exp = (format, includeEnv, suffix) => {
    const e = exportCollection(input, format, { includeEnv });
    write(`${name}.${suffix}`, e.content);
    meta[suffix] = { filename: e.filename, warnings: e.warnings };
  };
  for (const format of Object.keys(FORMATS)) {
    const ext = { bruno: 'bruno.json', postman: 'postman.json', openapi: 'openapi.json', 'openapi-yaml': 'openapi.yaml', html: 'docs.html' }[format];
    exp(format, true, ext);
  }
  exp('postman', false, 'postman-noenv.json');
  // With samples (last responses) and a fixed clock.
  const sf = path.join(dir, `${name}.samples.json`);
  const samples = fs.existsSync(sf) ? JSON.parse(fs.readFileSync(sf, 'utf8')) : {};
  const oa = toOpenApi(input, { samples });
  write(`${name}.openapi-samples.json`, JSON.stringify(oa.doc, null, 2));
  write(`${name}.openapi-samples.yaml`, yaml.dump(oa.doc, { noRefs: true, lineWidth: 120 }));
  meta['openapi-samples'] = { warnings: oa.warnings };
  const d = toHtmlDocs(input, { samples, now: NOW });
  write(`${name}.docs-samples.html`, d.html);
  meta['docs-samples'] = { warnings: d.warnings };
  write(`${name}.meta.json`, JSON.stringify(meta, null, 2));
  n++;
}
// Unknown format error message.
try { exportCollection({ name: 'x' }, 'nope'); } catch (e) { write('error-unknown-format.txt', e.message); }
console.log(`wrote expected outputs for ${n} fixtures to ${path.relative(repo, outDir)}`);
