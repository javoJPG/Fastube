import assert from 'node:assert/strict';
import { test } from 'node:test';
import { eachLimited, errorKind, mapLockup, mapMix, mapVideo, NotFoundError, parseRequest, RequestError } from '../src/map.mjs';

test('convierte un vídeo completo', () => {
  const v = mapVideo({
    video_id: '5C_HPTJg5ek', title: { text: 'Rust' }, author: { id: 'UC1', name: 'Fireship' },
    duration: { seconds: 149 }, published: { text: '5y ago' }, view_count: { text: '2 views' },
    thumbnails: [{ url: 'a' }, { url: 'b' }],
  });
  assert.deepEqual(v, {
    id: '5C_HPTJg5ek', title: 'Rust', channel_id: 'UC1', channel_name: 'Fireship', channel_avatar: null,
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
  assert.equal(errorKind(new NotFoundError('no')), 'not_found');
});

test('rechaza peticiones no válidas', () => {
  for (const bad of ['', '{', 'null', '{"v":2}', '{"v":1,"op":"x"}', '{"v":1,"op":"search","query":" "}',
    '{"v":1,"op":"search_more","query":"x"}', '{"v":1,"op":"toString"}',
    '{"v":1,"op":"mixes","seeds":["x"]}', '{"v":1,"op":"mix_more","token":"a b 1"}',
    '{"v":1,"op":"search_many","queries":[]}', '{"v":1,"op":"search_many","queries":["a"," "]}', '{"v":1,"op":"search_many","queries":"a"}',
    '{"v":1,"op":"channel","ids":[]}', '{"v":1,"op":"channel","ids":["xx"]}', '{"v":1,"op":"channel","ids":"UCsBjURrPoezykLs9EqgamOA"}']) {
    assert.throws(() => parseRequest(bad), RequestError);
  }
  assert.equal(parseRequest('{"v":1,"op":"search","query":"ñ"}').query, 'ñ');
  assert.deepEqual(parseRequest('{"v":1,"op":"search_many","queries":["a","b"]}').queries, ['a', 'b']);
});

test('convierte un mix', () => {
  const video = (videoId, title) => ({ playlistPanelVideoRenderer: {
    videoId, title: { simpleText: title }, lengthText: { simpleText: '3:24' },
    shortBylineText: { runs: [{ text: 'ROMA', navigationEndpoint: { browseEndpoint: { browseId: 'UC1' } } }] },
    thumbnail: { thumbnails: [{ url: 'chica' }, { url: 'grande' }] },
  } });
  const contents = [video('a', 'A'), video('b', 'B'), { otra: {} }];
  const mix = mapMix({ contents: { twoColumnWatchNextResults: { playlist: { playlist: { contents } } } } });
  assert.deepEqual(mix.end, { id: 'b', offset: 3 });
  assert.deepEqual(mix.videos[0], {
    id: 'a', title: 'A', channel_id: 'UC1', channel_name: 'ROMA', duration_s: 204,
    published_text: null, views_text: null, thumbnail: 'grande',
  });
  assert.deepEqual(mapMix({}), { videos: [], end: null });
});

const lockup = (parts, badges, extra) => ({
  content_type: 'VIDEO', content_id: 'aPqG5OIbiJo',
  metadata: { title: { text: 'T' }, metadata: { metadata_rows: [{ metadata_parts: parts.map((text) => ({ text: { text } })) }] } },
  content_image: { image: [{ url: 'grande' }, { url: 'chica' }], overlays: [{ badges: badges.map((text) => ({ text })) }, {}] },
  ...extra,
});

test('convierte un vídeo de una página de canal', () => {
  const v = mapLockup(lockup(['Lofi Girl', 'and otros', '214K', '3w ago'], ['4K', '1:05:48']));
  assert.deepEqual(v, {
    id: 'aPqG5OIbiJo', title: 'T', channel_id: null, channel_name: null, duration_s: 3948,
    published_text: '3w ago', views_text: '214K views', thumbnail: 'grande',
  });
  const live = mapLockup(lockup(['1.2K watching'], ['LIVE']));
  assert.deepEqual([live.duration_s, live.published_text, live.views_text], [null, null, null]);
  assert.equal(mapLockup(lockup([], [], { content_type: 'PLAYLIST' })), null);
  assert.equal(mapLockup({ content_type: 'VIDEO', content_id: 'x' }), null);
});

test('no pasa del límite a la vez y atiende a todos', async () => {
  let now = 0, most = 0;
  const done = [];
  await eachLimited([1, 2, 3, 4, 5, 6, 7], 3, async (n) => {
    most = Math.max(most, ++now);
    await new Promise((r) => setTimeout(r, 5));
    now--;
    done.push(n);
  });
  assert.equal(most, 3);
  assert.deepEqual(done.sort(), [1, 2, 3, 4, 5, 6, 7]);
});
