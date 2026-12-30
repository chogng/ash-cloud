let token = sessionStorage.getItem('ash-cloud') || '';
let onLogout;
export function session(expired) {
  onLogout = expired;
  return token;
}
export function authenticate(value) {
  token = value;
}
export function remember() {
  sessionStorage.setItem('ash-cloud', token);
}
export function logout() {
  token = '';
  sessionStorage.removeItem('ash-cloud');
  onLogout();
}

async function request(path, method, body, headers) {
  const credential = token;
  const response = await fetch('/v1/' + path, {
    method,
    body,
    headers: { ...headers, Authorization: 'Bearer ' + token },
    credentials: 'omit',
    redirect: 'error',
    cache: 'no-store',
  });
  if (credential !== token) throw new Error('当前会话已结束。');
  if (response.status === 304 && path === 'sync') return response;
  if (!response.ok) {
    if (response.status === 401) {
      logout();
      throw new Error('管理密钥无效，请重新输入。');
    }
    if (response.status === 409) throw new Error('版本已变化，请刷新后重试。');
    if (response.status === 413) throw new Error('上传内容超过大小限制。');
    const error = await response.json().catch(() => ({}));
    throw new Error(error.error || '操作失败 (' + response.status + ')');
  }
  return response;
}

export async function api(path, method = 'GET', body, headers = {}, binary = false) {
  const response = await request(path, method, body, headers);
  if (response.status === 204) return;
  return binary ? response.blob() : response.json();
}

// Keep the last authorized snapshot in this tab only. Callers discard stale
// requests before replacing either the revision or its matching catalog.
export async function pullCatalog(previous) {
  const headers = previous?.tag ? { 'If-None-Match': previous.tag } : {};
  const response = await request('sync', 'GET', undefined, headers);
  if (response.status === 304 && previous) return previous;
  return { tag: response.headers.get('ETag'), data: await response.json() };
}
