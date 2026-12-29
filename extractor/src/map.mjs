// Convierte los objetos de YouTube.js al formato propio de Fastube.

export function mapVideo(v) {
  const id = v.video_id ?? v.id;
  const title = v.title?.text;
  if (!id || !title) return null;
  return {
    id,
    title,
    channel_id: v.author?.id || null,
    channel_name: v.author?.name || null,
    // En los directos YouTube.js no da una duración útil.
    duration_s: v.duration?.seconds > 0 ? v.duration.seconds : null,
    published_text: v.published?.text || null,
    views_text: v.view_count?.text || null,
    thumbnail: v.thumbnails?.at(-1)?.url ?? null,
  };
}

/** Vídeo en el formato de las páginas de canal, donde los datos son solo textos. */
export function mapLockup(v) {
  const title = v.metadata?.title?.text;
  if (v.content_type !== 'VIDEO' || !v.content_id || !title) return null;
  const parts = (v.metadata.metadata?.metadata_rows ?? [])
    .flatMap((row) => row.metadata_parts ?? [])
    .map((part) => part.text?.text?.trim() ?? '');
  const badges = (v.content_image?.overlays ?? []).flatMap((o) => o.badges ?? []).map((b) => b.text);
  const views = parts.map((p) => /^([\d.,]+[KMB]?)(?: views?)?$/.exec(p)?.[1]).find(Boolean);
  return {
    id: v.content_id,
    title,
    channel_id: null,
    channel_name: null,
    duration_s: badges.map(parseDuration).find(Boolean) ?? null,
    published_text: parts.find((p) => / ago$/.test(p)) ?? null,
    views_text: views ? `${views} views` : null,
    // Van de mayor a menor; en la búsqueda, al revés.
    thumbnail: v.content_image?.image?.[0]?.url ?? null,
  };
}

/** `1:05:48` → 3948. */
function parseDuration(text) {
  if (!/^\d+(:\d\d){1,2}$/.test(text)) return null;
  return text.split(':').reduce((total, part) => total * 60 + Number(part), 0);
}

/** Ejecuta `task` con cada elemento, sin pasar de `limit` a la vez. */
export async function eachLimited(items, limit, task) {
  const queue = items.values();
  const worker = async () => {
    for (const item of queue) await task(item);
  };
  await Promise.all(Array.from({ length: limit }, worker));
}

/** Errores que el usuario puede entender; `parse` es todo lo demás. */
export function errorKind(e) {
  if (e instanceof RequestError) return 'bad_request';
  if (e instanceof OldNodeError) return 'old_node';
  if (e instanceof NotFoundError) return 'not_found';
  const status = /failed with status code (\d+)/.exec(e?.message)?.[1];
  if (status === '403' || status === '429') return 'blocked';
  if (status === '404') return 'not_found';
  if (status) return 'network';
  if (e instanceof TypeError && e.message === 'fetch failed') return 'network';
  return 'parse';
}

export class RequestError extends Error {}
export class OldNodeError extends Error {}
export class NotFoundError extends Error {}

/** Dato obligatorio de cada operación. */
const FIELDS = { search: 'query', search_more: 'token', suggest: 'query', channel: 'ids', channel_more: 'token' };

export function parseRequest(text) {
  let req;
  try {
    req = JSON.parse(text);
  } catch {
    throw new RequestError('la petición no es JSON');
  }
  if (req?.v !== 1) throw new RequestError('versión de petición no admitida');
  const field = Object.hasOwn(FIELDS, req.op) ? FIELDS[req.op] : null;
  if (!field) throw new RequestError('operación desconocida');
  const valid = field === 'ids' ? areChannels(req.ids) : typeof req[field] === 'string' && req[field].trim();
  if (!valid) throw new RequestError(`falta ${field} o no es válido`);
  return req;
}

function areChannels(ids) {
  return Array.isArray(ids) && ids.length > 0 && ids.every((id) => /^UC[\w-]{22}$/.test(id));
}
