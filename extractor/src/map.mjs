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

/** Errores que el usuario puede entender; `parse` es todo lo demás. */
export function errorKind(e) {
  if (e instanceof RequestError) return 'bad_request';
  if (e instanceof OldNodeError) return 'old_node';
  const status = /failed with status code (\d+)/.exec(e?.message)?.[1];
  if (status === '403' || status === '429') return 'blocked';
  if (status === '404') return 'not_found';
  if (status) return 'network';
  if (e instanceof TypeError && e.message === 'fetch failed') return 'network';
  return 'parse';
}

export class RequestError extends Error {}
export class OldNodeError extends Error {}

/** Dato obligatorio de cada operación. */
const FIELDS = { search: 'query', search_more: 'token', suggest: 'query' };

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
  if (typeof req[field] !== 'string' || !req[field].trim()) {
    throw new RequestError(`falta ${field}`);
  }
  return req;
}
