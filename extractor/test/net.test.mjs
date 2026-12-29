// Pruebas contra YouTube con el archivo empaquetado, el mismo que usa Fastube.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const script = fileURLToPath(new URL('../dist/extractor.mjs', import.meta.url));

function ask(request, args = []) {
  const r = spawnSync(process.execPath, [...args, script], {
    input: JSON.stringify(request), encoding: 'utf8', timeout: 20_000,
  });
  const lines = r.stdout.trim().split('\n');
  assert.equal(lines.length, 1, r.stderr);
  return JSON.parse(lines[0]);
}

test('busca vídeos', () => {
  const r = ask({ v: 1, op: 'search', query: 'canción en español' });
  assert.equal(r.ok, true, JSON.stringify(r));
  assert.ok(r.videos.length >= 10);
  assert.ok(r.videos.every((v) => /^[\w-]{11}$/.test(v.id)));
  assert.ok(r.videos.filter((v) => v.duration_s && v.channel_name && v.thumbnail).length >= r.videos.length / 2);
});

test('sin resultados no es un error', () => {
  const r = ask({ v: 1, op: 'search', query: 'zxqwvkjhgfdpoiu98217364zzqqxx"kjhkjh"' });
  assert.equal(r.ok, true, JSON.stringify(r));
});

test('sin red responde con un error de red', () => {
  const noDns = 'data:text/javascript,import dns from "node:dns";dns.lookup=(h,o,c)=>(c??o)(Object.assign(new Error("ENOTFOUND"),{code:"ENOTFOUND"}))';
  const r = ask({ v: 1, op: 'search', query: 'rust' }, ['--import', noDns]);
  assert.equal(r.ok, false);
  assert.equal(r.error.kind, 'network', JSON.stringify(r));
});
