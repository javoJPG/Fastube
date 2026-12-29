// Lee una petición JSON por la entrada estándar y responde con una línea JSON.
// La salida estándar es solo para la respuesta: los avisos van a la de errores.
console.log = console.info = console.debug = console.error;

import { text } from 'node:stream/consumers';
import { Innertube, YT, YTNodes } from 'youtubei.js';
import { errorKind, mapVideo, OldNodeError, parseRequest } from './map.mjs';

const operations = {
  async search(yt, { query }) {
    return page(await yt.search(query, { type: 'video' }));
  },
  async search_more(yt, { token }) {
    const response = await yt.actions.execute('/search', { continuation: token });
    return page(new YT.Search(yt.actions, response));
  },
  async suggest(yt, { query }) {
    return { suggestions: await yt.getSearchSuggestions(query) };
  },
};

function page(result) {
  const more = result.memo.getType(YTNodes.ContinuationItem).at(-1);
  return {
    videos: [...result.videos].map(mapVideo).filter(Boolean),
    next: more?.endpoint?.payload?.token ?? null,
  };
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

let reply;
try {
  if (parseInt(process.versions.node) < 22) throw new OldNodeError(process.versions.node);
  reply = { ok: true, ...(await run(parseRequest(await text(process.stdin)))) };
} catch (e) {
  console.error(e);
  reply = { ok: false, error: { kind: errorKind(e), message: String(e?.message ?? e).slice(0, 300) } };
}
// Salir en cuanto se escriba: las conexiones abiertas retrasarían el cierre.
process.stdout.write(JSON.stringify(reply) + '\n', () => process.exit(0));
