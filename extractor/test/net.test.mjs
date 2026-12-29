// Pruebas contra YouTube con el archivo empaquetado, el mismo que usa Fastube.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const script = fileURLToPath(new URL('../dist/extractor.mjs', import.meta.url));

function askAll(request, args = []) {
  const r = spawnSync(process.execPath, [...args, script], {
    input: JSON.stringify(request), encoding: 'utf8', timeout: 20_000,
  });
  return r.stdout.trim().split('\n').map((line) => JSON.parse(line));
}

function ask(request, args) {
  const replies = askAll(request, args);
  assert.equal(replies.length, 1);
  return replies[0];
}

test('busca vídeos', () => {
  const r = ask({ v: 1, op: 'search', query: 'canción en español' });
  assert.equal(r.ok, true, JSON.stringify(r));
  assert.ok(r.videos.length >= 10);
  assert.ok(r.videos.every((v) => /^[\w-]{11}$/.test(v.id)));
  assert.ok(r.videos.filter((v) => v.duration_s && v.channel_name && v.thumbnail).length >= r.videos.length / 2);
  assert.ok(r.videos.every((v) => v.channel_avatar?.startsWith('https://yt3.')), JSON.stringify(r.videos[0]));
});

test('sigue con la página siguiente en otro proceso', () => {
  const first = ask({ v: 1, op: 'search', query: 'rust programming' });
  const second = ask({ v: 1, op: 'search_more', token: first.next });
  assert.equal(second.ok, true, JSON.stringify(second));
  assert.ok(second.videos.length >= 10 && second.next);
  const seen = new Set(first.videos.map((v) => v.id));
  assert.ok(second.videos.some((v) => !seen.has(v.id)));
});

test('sugiere búsquedas', () => {
  const r = ask({ v: 1, op: 'suggest', query: 'canci' });
  assert.ok(r.suggestions.length > 3 && r.suggestions.every((s) => typeof s === 'string'), JSON.stringify(r));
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

test('el fallo de un canal no afecta a los demás', () => {
  const [fireship, missing, music, news] = ['UCsBjURrPoezykLs9EqgamOA', 'UCaaaaaaaaaaaaaaaaaaaaaa', 'UC-9-kyTW8ZkZNDHQJ6FgpwQ', 'UCoMdktPbSTixAyNGwb-UYkQ'];
  const replies = askAll({ v: 1, op: 'channel', ids: [fireship, missing, music, news] });
  assert.equal(replies.length, 4);
  const by = Object.fromEntries(replies.map((r) => [r.id, r]));
  assert.equal(by[missing].error.kind, 'not_found');
  assert.deepEqual([by[music].ok, by[music].videos], [true, []], 'no tiene pestaña de vídeos');
  for (const id of [fireship, news]) {
    assert.ok(by[id].videos.length >= 20 && by[id].next && by[id].avatar?.startsWith('https://yt3.'));
    assert.ok(by[id].videos.filter((v) => v.duration_s && v.published_text && v.views_text && v.thumbnail).length >= 15);
  }
  const more = ask({ v: 1, op: 'channel_more', token: by[fireship].next });
  assert.ok(more.ok && more.next && more.videos.length >= 20, JSON.stringify(more).slice(0, 300));
  const seen = new Set(by[fireship].videos.map((v) => v.id));
  assert.ok(more.videos.every((v) => !seen.has(v.id)));
});

test('hace un mix, lo sigue y admite vídeos que no lo tienen', () => {
  const [song, talk] = ['dQw4w9WgXcQ', '5C_HPTJg5ek'];
  const by = Object.fromEntries(askAll({ v: 1, op: 'mixes', seeds: [song, talk] }).map((r) => [r.seed, r]));
  assert.deepEqual([by[talk].ok, by[talk].videos, by[talk].next], [true, [], null]);
  const { videos, next } = by[song];
  assert.equal(videos[0].id, song);
  assert.ok(videos.length >= 20 && videos.every((v) => v.duration_s && v.channel_name && v.thumbnail), JSON.stringify(videos[1]));
  const more = ask({ v: 1, op: 'mix_more', token: next });
  const seen = new Set(videos.map((v) => v.id));
  assert.ok(more.next && more.videos.filter((v) => !seen.has(v.id)).length >= 10, JSON.stringify(more).slice(0, 300));
});
