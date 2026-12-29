import assert from 'node:assert/strict';
import { test } from 'node:test';
import { errorKind, mapVideo, parseRequest, RequestError } from '../src/map.mjs';

test('convierte un vídeo completo', () => {
  const v = mapVideo({
    video_id: '5C_HPTJg5ek', title: { text: 'Rust' }, author: { id: 'UC1', name: 'Fireship' },
    duration: { seconds: 149 }, published: { text: '5y ago' }, view_count: { text: '2 views' },
    thumbnails: [{ url: 'a' }, { url: 'b' }],
  });
  assert.deepEqual(v, {
    id: '5C_HPTJg5ek', title: 'Rust', channel_id: 'UC1', channel_name: 'Fireship',
    duration_s: 149, published_text: '5y ago', views_text: '2 views', thumbnail: 'b',
  });
});

test('admite datos que faltan y descarta lo que no tiene id o título', () => {
  const v = mapVideo({ video_id: 'x', title: { text: 'Directo' }, duration: { seconds: NaN } });
  assert.equal(v.duration_s, null);
  assert.equal(v.channel_name, null);
  assert.equal(mapVideo({ title: { text: 'sin id' } }), null);
  assert.equal(mapVideo({ video_id: 'x' }), null);
});

test('clasifica los errores', () => {
  assert.equal(errorKind(new TypeError('fetch failed')), 'network');
  assert.equal(errorKind(new Error('Request to x failed with status code 429')), 'blocked');
  assert.equal(errorKind(new Error('Request to x failed with status code 503')), 'network');
  assert.equal(errorKind(new TypeError('x is undefined')), 'parse');
});

test('rechaza peticiones no válidas', () => {
  for (const bad of ['', '{', 'null', '{"v":2}', '{"v":1,"op":"x"}', '{"v":1,"op":"search","query":" "}',
    '{"v":1,"op":"search_more","query":"x"}', '{"v":1,"op":"toString"}']) {
    assert.throws(() => parseRequest(bad), RequestError);
  }
  assert.equal(parseRequest('{"v":1,"op":"search","query":"ñ"}').query, 'ñ');
});
