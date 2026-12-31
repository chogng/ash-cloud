let token = sessionStorage.getItem('ash-cloud') || '';
let onLogout;
export function session(expired) {
  onLogout = expired;
  return token;
}
export function authenticate(value) {
  token = value;
}
export function remember(enabled = true) {
  if (enabled) sessionStorage.setItem('ash-cloud', token);
  else sessionStorage.removeItem('ash-cloud');
}
export function logout(reason = '') {
  token = '';
  sessionStorage.removeItem('ash-cloud');
  onLogout(typeof reason === 'string' ? reason : '');
}

async function request(path, method, body, headers) {
  const credential = token;
  let response;
  try {
    response = await fetch('/v1/' + path, {
      method,
      body,
      headers: { ...headers, Authorization: 'Bearer ' + token },
      credentials: 'omit',
      redirect: 'error',
      cache: 'no-store',
    });
  } catch {
    throw new Error('无法连接到 Ash Cloud，请检查服务和网络。');
  }
  if (credential !== token) throw new Error('当前会话已结束。');
  if (response.status === 410 && path.startsWith('sync?')) return response;
  if (!response.ok) {
    if (response.status === 401) {
      logout('管理密钥无效或授权已撤销，请重新登录。');
      throw new Error('管理密钥无效，请重新输入。');
    }
    if (path.startsWith('admin/collaboration/')) {
      if (response.status === 403) throw new Error('请检查协作密钥、成员身份和操作权限。');
      if (response.status === 409) throw new Error('数据或配置已经变更，请刷新后重试。');
      if (response.status === 503) throw new Error('媒体服务不可用或房间仍在使用中，请先检查媒体服务。');
      if (response.status === 400 || response.status === 422)
        throw new Error('无法保存，请检查输入、重复名称和成员权限。');
      throw new Error('协作服务请求失败 (' + response.status + ')');
    }
    if (path === 'pair/device-code' && response.status === 409)
      throw new Error('该账户已有同名设备，请换个名称或先撤销旧设备。');
    if (response.status === 429) throw new Error('已有任务在运行或请求过于频繁，请稍后再试。');
    if (response.status === 404) throw new Error('资源不存在或已被移除，请刷新后重试。');
    if (response.status === 409) throw new Error('版本已变化，请刷新后重试。');
    if (response.status === 507) throw new Error('存储配额或磁盘剩余空间不足。');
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

const collections = ['shares', 'sites', 'files'];
const key = (item) => item.id ?? item.name;
const time = (item) => item.modifiedAt ?? item.sharedAt ?? item.createdAt;
const compare = (a, b) => time(b) - time(a) || (key(a) < key(b) ? -1 : key(a) > key(b) ? 1 : 0);

// Never mutate the active catalog until every page has succeeded. A changed
// origin or a pruned journal invalidates the entire cursor, including partial pages.
export async function pullCatalog(previous, canReset = true) {
  const credential = token;
  const maps = {};
  let cursor = previous?.cursor;
  for (;;) {
    if (credential !== token) throw new Error('当前会话已结束。');
    const path = 'sync?limit=100' + (cursor ? '&since=' + encodeURIComponent(cursor) : '');
    const response = await request(path, 'GET');
    if (response.status === 410) {
      if (canReset) return pullCatalog(undefined, false);
      throw new Error('目录变化过快，请重新刷新。');
    }
    const page = await response.json();
    if (!page.cursor || (page.more && cursor === page.cursor)) throw new Error('同步响应无效。');
    for (const name of collections) {
      if (!page[name].length && !page.deleted[name].length) continue;
      maps[name] ??= new Map((previous?.data[name] || []).map((item) => [key(item), item]));
      for (const id of page.deleted[name]) maps[name].delete(id);
      for (const item of page[name]) maps[name].set(key(item), item);
    }
    cursor = page.cursor;
    if (!page.more) break;
  }
  const data = {};
  for (const name of collections) {
    data[name] = maps[name] ? [...maps[name].values()].sort(compare) : previous?.data[name] || [];
  }
  return { cursor, data };
}
