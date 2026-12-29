// Lee una petición JSON por la entrada estándar y responde con una línea JSON.
// La salida estándar es solo para la respuesta: los avisos van a la de errores.
console.log = console.info = console.debug = console.error;

import { text } from 'node:stream/consumers';
import { Innertube } from 'youtubei.js';
import { errorKind, mapVideo, OldNodeError, parseRequest } from './map.mjs';

async function search({ query }) {
  const yt = await Innertube.create({ retrieve_player: false, lang: 'en' });
  const result = await yt.search(query, { type: 'video' });
  return { videos: [...result.videos].map(mapVideo).filter(Boolean) };
}

let reply;
try {
  if (parseInt(process.versions.node) < 22) throw new OldNodeError(process.versions.node);
  reply = { ok: true, ...(await search(parseRequest(await text(process.stdin)))) };
} catch (e) {
  console.error(e);
  reply = { ok: false, error: { kind: errorKind(e), message: String(e?.message ?? e).slice(0, 300) } };
}
// Salir en cuanto se escriba: las conexiones abiertas retrasarían el cierre.
process.stdout.write(JSON.stringify(reply) + '\n', () => process.exit(0));
