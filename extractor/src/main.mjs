// Lee una petición JSON por la entrada estándar y responde con una línea JSON,
// o con una por canal. La salida estándar es solo para la respuesta: los avisos van a la de errores.
console.log = console.info = console.debug = console.error;

import { text } from 'node:stream/consumers';
import { Innertube, Parser, YT, YTNodes } from 'youtubei.js';
import { eachLimited, errorKind, mapLockup, mapMix, mapVideo, channelAvatar, NotFoundError, OldNodeError, parseRequest } from './map.mjs';

/** Pestaña «Vídeos» de un canal, los más recientes primero. */
const VIDEOS_TAB = 'EgZ2aWRlb3PyBgQKAjoA';
/** Canales o búsquedas que se piden a la vez. */
const AT_ONCE = 4;

const operations = {
  async search(yt, { query }) {
    return searchPage(await yt.search(query, { type: 'video' }));
  },
  async search_more(yt, { token }) {
    const response = await yt.actions.execute('/search', { continuation: token });
    return searchPage(new YT.Search(yt.actions, response));
  },
  /** Una línea por búsqueda, como en `channel`. */
  async search_many(yt, { queries }) {
    await eachLimited(queries, AT_ONCE, async (query) => {
      try {
        send({ ok: true, query, ...(await operations.search(yt, { query })) });
      } catch (e) {
        send({ query, ...failure(e) });
      }
    });
  },
  /** El mix que YouTube hace a partir de cada vídeo, una línea por cada uno. */
  async mixes(yt, { seeds }) {
    await eachLimited(seeds, AT_ONCE, async (seed) => {
      try {
        send({ ok: true, seed, ...(await mixPage(yt, seed, seed, 0)) });
      } catch (e) {
        send({ seed, ...failure(e) });
      }
    });
  },
  async mix_more(yt, { token }) {
    const [seed, last, index] = token.split(' ');
    return mixPage(yt, seed, last, Number(index));
  },
  async suggest(yt, { query }) {
    return { suggestions: await yt.getSearchSuggestions(query) };
  },
  /** Una línea por canal, según llegan: el fallo de uno no afecta a los demás. */
  async channel(yt, { ids }) {
    await eachLimited(ids, AT_ONCE, async (id) => {
      try {
        send({ ok: true, id, ...(await channelPage(yt, id)) });
      } catch (e) {
        send({ id, ...failure(e) });
      }
    });
  },
  async channel_more(yt, { token }) {
    const { data } = await yt.actions.execute('/browse', { continuation: token });
    const parsed = Parser.parseResponse(data);
    return gridPage(parsed.on_response_received_endpoints_memo ?? parsed.on_response_received_actions_memo);
  },
};

async function channelPage(yt, id) {
  const { data } = await yt.actions.execute('/browse', { browseId: id, params: VIDEOS_TAB });
  const alert = data.alerts?.find((a) => a.alertRenderer?.type === 'ERROR')?.alertRenderer;
  if (alert && !data.contents) throw new NotFoundError(alert.text?.simpleText ?? 'canal no disponible');
  const memo = Parser.parseResponse(data).contents_memo;
  // Sin pestaña «Vídeos», YouTube responde con la portada, que mezcla otras cosas.
  const tab = memo?.getType(YTNodes.Tab).find((t) => t.selected);
  const found = tab?.title === 'Videos' ? gridPage(memo) : { videos: [], next: null };
  return { ...found, avatar: channelAvatar(data) };
}

/** Un mix no tiene final: se sigue pidiendo desde su último vídeo. */
async function mixPage(yt, seed, last, index) {
  const { data } = await yt.actions.execute('/next', { videoId: last, playlistId: `RD${seed}`, playlistIndex: index });
  const { videos, end } = mapMix(data);
  return { videos, next: end && end.id !== last ? `${seed} ${end.id} ${index + end.offset}` : null };
}

function searchPage(result) {
  return page([...result.videos].map(mapVideo), result.memo);
}

/** YouTube usa dos formatos para lo mismo, según el momento. */
function gridPage(memo) {
  if (!memo) throw new Error('respuesta de canal sin contenido');
  const videos = memo.getType(YTNodes.LockupView).map(mapLockup);
  return page(videos.concat(memo.getType(YTNodes.Video).map(mapVideo)), memo);
}

function page(videos, memo) {
  const more = memo.getType(YTNodes.ContinuationItem).at(-1);
  return { videos: videos.filter(Boolean), next: more?.endpoint?.payload?.token ?? null };
}

function send(reply) {
  process.stdout.write(JSON.stringify(reply) + '\n');
}

function failure(e) {
  console.error(e);
  return { ok: false, error: { kind: errorKind(e), message: String(e?.message ?? e).slice(0, 300) } };
}

async function run(request) {
  const yt = await Innertube.create({
    // Los streams los obtiene yt-dlp, y la configuración remota no hace falta:
    // sin ambas cosas cada consulta tarda alrededor de un segundo menos.
    retrieve_player: false,
    retrieve_innertube_config: false,
    lang: 'en',
  });
  return operations[request.op](yt, request);
}

try {
  if (parseInt(process.versions.node) < 22) throw new OldNodeError(process.versions.node);
  const reply = await run(parseRequest(await text(process.stdin)));
  if (reply) send({ ok: true, ...reply });
} catch (e) {
  send(failure(e));
}
// Salir en cuanto se escriba: las conexiones abiertas retrasarían el cierre.
process.stdout.write('', () => process.exit(0));
