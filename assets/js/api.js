// The JSON API (docs/API.md). Every write carries X-HouseOps: 1; nothing is cached here.

export class ApiError extends Error {
  constructor(status, message, candidates, code) {
    super(message);
    this.status = status;
    this.code = code || '';
    this.candidates = candidates || [];
  }
}

async function call(method, path, body, isForm) {
  const headers = { Accept: 'application/json' };
  if (method !== 'GET') headers['X-HouseOps'] = '1';
  let payload;
  if (body !== undefined) {
    if (isForm) payload = body;
    else { headers['Content-Type'] = 'application/json'; payload = JSON.stringify(body); }
  }
  let res;
  try {
    res = await fetch(path, { method, headers, body: payload, credentials: 'same-origin', cache: 'no-store', redirect: 'manual' });
  } catch (e) {
    throw new ApiError(0, 'offline');
  }
  // The API never redirects: this is the proxy sending an expired login to the sign-in page.
  // Followed, it would fail at the page's connect-src and read as offline.
  if (res.type === 'opaqueredirect') throw new ApiError(401, 'signed out');
  if (res.status === 204) return null;
  let data = null;
  const text = await res.text();
  if (text) {
    try { data = JSON.parse(text); } catch (e) { data = null; }
  }
  if (!res.ok) throw new ApiError(res.status, (data && data.error) || res.statusText || String(res.status), data && data.candidates, data && data.code);
  return data;
}

export const get = (path) => call('GET', path);
export const post = (path, body) => call('POST', path, body);
export const patch = (path, body) => call('PATCH', path, body);
export const del = (path) => call('DELETE', path);

/** One photo for an item (multipart, field `file`). */
export function upload(itemId, file) {
  const form = new FormData();
  form.append('file', file, file.name || 'photo.jpg');
  return call('POST', '/api/items/' + itemId + '/photos', form, true);
}

/** A query string from an object, without empty values. */
export function qs(params) {
  const parts = Object.entries(params || {})
    .filter(([, v]) => v != null && v !== '')
    .map(([k, v]) => encodeURIComponent(k) + '=' + encodeURIComponent(v));
  return parts.length ? '?' + parts.join('&') : '';
}
