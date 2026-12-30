'use strict';
const $ = (selector) => document.querySelector(selector);
const dialog = $('dialog');
const fields = $('#fields');
let token = sessionStorage.getItem('ash-cloud') || '';
let info, timer, action;
let tab = 'shares';
let catalog = { shares: [], sites: [], files: [] };

const labels = {
  shares: [
    'share',
    '新建分享',
    '还没有分享链接',
    '可以分享 Markdown 文本，或从 Ash 分享对话和作品。',
    '持有链接且能连接此服务的设备可以查看。私有对话不会在这里显示。',
  ],
  sites: [
    'sites',
    '发布站点',
    '还没有站点',
    '选择 HTML 文件，或上传包含 index.html 的静态网站目录。',
    '每个站点独占一个端口。更新和回滚会保留原来的地址。',
  ],
  files: [
    'files',
    '上传文件',
    '还没有文件',
    '上传后只有管理员能下载。需要分享时再创建链接。',
    '撤销链接只会停止新的下载，原文件仍然保留。',
  ],
};
const lifetime =
  '<label>有效期<select id="ttl"><option value="86400">1 天</option><option selected value="604800">7 天</option><option value="2592000">30 天</option><option value="0">永久</option></select></label>';
const date = (time) =>
  new Date(time).toLocaleString('zh-CN', {
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  });
const expires = (t) => (t ? date(t) + ' 到期' : '永久有效');
function size(n) {
  if (n < 1024) return n + ' B';
  return n < 1048576 ? (n / 1024).toFixed(1) + ' KB' : (n / 1048576).toFixed(1) + ' MB';
}

function el(tag, text, cls) {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  if (cls) node.className = cls;
  return node;
}
function icon(id) {
  const node = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  const use = document.createElementNS(node.namespaceURI, 'use');
  use.setAttribute('href', '#' + id);
  node.append(use);
  return node;
}
function button(text, handler, cls) {
  const b = el('button', text, cls);
  b.type = 'button';
  b.onclick = async () => {
    b.disabled = true;
    try {
      await handler();
    } catch (e) {
      showError(e);
    } finally {
      b.disabled = false;
    }
  };
  return b;
}
function toast(message) {
  clearTimeout(timer);
  $('#toast').textContent = message;
  $('#toast').hidden = false;
  timer = setTimeout(() => {
    $('#toast').hidden = true;
  }, 3500);
}
function showError(e) {
  if (dialog.open) $('#problem').textContent = e.message;
  else if ($('#console').hidden) $('#warning').textContent = e.message;
  else toast(e.message);
}
async function copy(url) {
  try {
    await navigator.clipboard.writeText(url);
    toast('已复制链接');
  } catch {
    window.prompt('复制链接', url);
  }
}
function copyButton(url) {
  const b = button('复制链接', () => copy(url));
  b.prepend(icon('copy'));
  return b;
}
function logout() {
  token = '';
  sessionStorage.removeItem('ash-cloud');
  dialog.close();
  $('#console').hidden = true;
  $('#login').hidden = false;
  $('#items').replaceChildren();
  $('#key').value = '';
  $('#key').focus();
}
async function api(path, method = 'GET', body, headers = {}, binary = false) {
  const response = await fetch('/v1/' + path, {
    method,
    body,
    headers: { ...headers, Authorization: 'Bearer ' + token },
    credentials: 'omit',
    redirect: 'error',
    cache: 'no-store',
  });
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
  if (response.status === 204) return;
  return binary ? response.blob() : response.json();
}
async function refresh() {
  const [shares, sites, files] = await Promise.all(Object.keys(catalog).map((k) => api(k)));
  catalog = { shares, sites, files };
  render();
}
async function connect() {
  $('#warning').textContent = '';
  info = await api('info');
  await refresh();
  sessionStorage.setItem('ash-cloud', token);
  $('#key').value = '';
  $('#host').textContent = new URL(info.origin).host;
  $('#login').hidden = true;
  $('#console').hidden = false;
}
function modal(title, html, confirm, handler) {
  $('dialog h2').textContent = title;
  $('#problem').textContent = '';
  // Only static form templates are parsed as markup. Server values use textContent.
  fields.innerHTML = html;
  $('#save').hidden = !handler;
  $('#save').textContent = confirm;
  $('#cancel').textContent = handler ? '取消' : '关闭';
  action = handler;
  dialog.showModal();
}
function confirmAction(title, message, label, task) {
  modal(title, '<p></p>', label, task);
  $('#fields p').textContent = message;
}
function entry(text, control) {
  const row = el('div', null, 'entry');
  row.append(el('span', text), control);
  fields.append(row);
}
function newShare() {
  modal(
    '新建分享',
    '<label>标题<input id="title" required maxlength="256" placeholder="分享标题" autofocus></label><label>正文<textarea id="text" required placeholder="支持 Markdown"></textarea></label>' +
      lifetime,
    '创建链接',
    async () => {
      const title = $('#title').value.trim(),
        text = $('#text').value.trim();
      if (!title || !text) throw new Error('请输入标题和正文。');
      const id = Date.now() + '-' + crypto.randomUUID();
      const payload = JSON.stringify({ title, text });
      await api('shares/' + id + '?ttl=' + $('#ttl').value, 'PUT', payload, {
        'Content-Type': 'application/vnd.ash.note+json',
      });
      toast('分享已创建');
    },
  );
}
function publish(site) {
  modal(
    site ? '更新站点' : '发布站点',
    '<label>站点名称<input id="slug" required pattern="[a-z0-9][a-z0-9\\-]{0,62}" placeholder="例如 project-demo" maxlength="63"></label>' +
      '<label>上传方式<select id="mode"><option>单个 HTML 文件</option><option>网站目录</option></select></label>' +
      '<label>选择内容<input type="file" id="bundle" required accept=".html,.htm"></label>' +
      '<label><input type="checkbox" id="spa"> 单页应用路由回退</label>' +
      '<small>只上传准备好的静态内容，最多 64 MiB、2048 个文件。网络内的访问者可以运行站点脚本。</small>',
    site ? '发布新版本' : '发布',
    async () => {
      const slug = $('#slug').value;
      if (!site && catalog.sites.some((s) => s.name === slug))
        throw new Error('站点已存在，请从列表选择更新。');
      const data = new FormData();
      const dir = $('#mode').selectedIndex === 1;
      let count = 0,
        total = 0;
      for (const file of $('#bundle').files) {
        const path = dir ? file.webkitRelativePath.split('/').slice(1).join('/') : 'index.html';
        if (path.split('/').some((part) => part.startsWith('.') || part === 'node_modules')) continue;
        total += file.size;
        count++;
        data.append(path, file, file.name);
      }
      if (!data.has('index.html')) throw new Error('请选取根目录包含 index.html 的文件夹。');
      if (total > info.maxBytes || count > 2048) throw new Error('站点超过上传限制。');
      await api('sites/' + slug + '?spa=' + $('#spa').checked, 'PUT', data, {
        'If-Match': String(site?.active || 0),
      });
      toast('站点已发布');
    },
  );
  if (site) {
    $('#slug').value = site.name;
    $('#slug').readOnly = true;
    $('#spa').checked = site.versions.find((v) => v.version === site.active)?.spa || false;
  }
  $('#mode').onchange = () => {
    const dir = $('#mode').selectedIndex === 1;
    const input = $('#bundle');
    input.value = '';
    input.webkitdirectory = dir;
    input.multiple = dir;
    input.accept = dir ? '' : '.html,.htm';
  };
}
function historyFor(site) {
  modal(site.name + ' · 历史版本', '', '', null);
  for (const v of site.versions) {
    const label = 'v' + v.version + ' · ' + date(v.createdAt) + ' · ' + size(v.bytes);
    entry(
      label,
      site.active === v.version
        ? el('span', '当前版本', 'status')
        : button(
            '发布此版本',
            async () => {
              await api('sites/' + site.name + '/rollback/' + v.version, 'POST');
              dialog.close();
              await refresh();
              toast('已发布 v' + v.version);
            },
            'secondary',
          ),
    );
  }
}
function upload() {
  modal(
    '上传文件',
    '<label>选择文件<input id="file" type="file" required></label><small>单个文件最大 64 MiB，上传后默认为私有。</small>',
    '上传',
    async () => {
      const data = new FormData();
      const file = $('#file').files[0];
      if (file.size > info.maxBytes) throw new Error('文件超过 64 MiB。');
      data.append('file', file);
      await api('files', 'POST', data);
      toast('文件已上传');
    },
  );
}
async function download(file) {
  const data = await api('files/' + file.id, 'GET', undefined, {}, true);
  const a = el('a');
  a.download = file.name;
  a.href = URL.createObjectURL(data);
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 30000);
}
function row(item) {
  const result = el('div', null, 'row');
  const mark = el('div', null, 'mark');
  mark.append(icon(labels[tab][0]));
  const meta = el('div', null, 'summary');
  const actions = el('div', null, 'actions');
  const title = item.name || item.title;
  const heading = el('strong');
  const status = el('span', null, 'status');
  const text = el('small');
  const path = tab + '/' + (item.id || item.name);
  const live = tab === 'sites' ? item.active : item.url;
  if (live) {
    const a = el('a', title);
    a.href = item.url;
    a.target = '_blank';
    a.rel = 'noopener noreferrer';
    heading.append(a);
    actions.append(copyButton(item.url));
  } else {
    heading.textContent = title;
    status.classList.add('off');
  }
  heading.title = title;
  if (tab === 'shares') {
    text.textContent =
      { note: '文本', chat: '对话', pages: '作品' }[item.kind] + ' · ' + expires(item.expiresAt);
    status.textContent = '分享中';
    actions.append(
      button('有效期', () =>
        modal('更改有效期', lifetime, '保存', () =>
          api(path + '?ttl=' + $('#ttl').value, 'PATCH', undefined, { 'If-Match': item.version }),
        ),
      ),
    );
    actions.append(
      button(
        '撤销',
        () =>
          confirmAction('撤销分享', '撤销后将无法通过原链接访问“' + title + '”。', '撤销', () =>
            api(path, 'DELETE'),
          ),
        'danger',
      ),
    );
  } else if (tab === 'sites') {
    const v = item.versions.find((v) => v.version === item.active);
    text.textContent = (v ? 'v' + v.version + ' · ' + size(v.bytes) + ' · ' : '') + date(item.modifiedAt);
    status.textContent = live ? '已发布' : '已下线';
    actions.append(
      button('更新', () => publish(item)),
      button('历史版本', () => historyFor(item)),
    );
    if (live)
      actions.append(
        button(
          '下线',
          () =>
            confirmAction('下线站点', '停止访问“' + title + '”，保留全部版本。', '下线', () =>
              api(path + '/unpublish', 'POST'),
            ),
          'danger',
        ),
      );
    else
      actions.append(
        button(
          '删除',
          () =>
            confirmAction('删除站点', '将永久删除“' + title + '”的所有版本。', '删除', () =>
              api(path, 'DELETE'),
            ),
          'danger',
        ),
      );
  } else {
    text.textContent = size(item.bytes) + ' · ' + (live ? expires(item.expiresAt) : date(item.createdAt));
    status.textContent = live ? '分享中' : '私有';
    actions.append(button('下载', () => download(item)));
    if (live)
      actions.append(
        button('撤销链接', () =>
          confirmAction('撤销链接', '链接将失效，文件仍会保留。', '撤销', () =>
            api(path + '/link', 'DELETE'),
          ),
        ),
      );
    else
      actions.append(
        button('创建链接', () =>
          modal('创建下载链接', lifetime, '创建', () => api(path + '/link?ttl=' + $('#ttl').value, 'POST')),
        ),
      );
    actions.append(
      button(
        '删除',
        () =>
          confirmAction('删除文件', '将删除“' + title + '”并撤销下载链接。', '删除', () =>
            api(path, 'DELETE'),
          ),
        'danger',
      ),
    );
  }
  meta.append(heading, text);
  result.append(mark, meta, status, actions);
  return result;
}
function render() {
  const [glyph, create, empty, hint, foot] = labels[tab];
  for (const b of document.querySelectorAll('nav button')) {
    b.classList.toggle('active', b.dataset.tab === tab);
    b.setAttribute('aria-pressed', String(b.dataset.tab === tab));
    b.querySelector('span').textContent = catalog[b.dataset.tab].length;
  }
  $('#add span').textContent = create;
  $('#foot').textContent = foot;
  const q = $('#find').value.toLowerCase().trim();
  const rows = catalog[tab].filter((item) => (item.name || item.title).toLowerCase().includes(q));
  const items = $('#items');
  items.replaceChildren(...rows.map(row));
  if (!rows.length) {
    const block = el('div', null, 'empty');
    const mark = el('div', null, 'mark');
    mark.append(icon(q ? 'search' : glyph));
    block.append(mark, el('h2', q ? '没有匹配项' : empty), el('small', q ? '尝试其他关键词。' : hint));
    items.append(block);
  }
}
$('#editor').onsubmit = async (e) => {
  e.preventDefault();
  if (!action || $('#save').disabled) return;
  $('#save').disabled = true;
  $('#problem').textContent = '';
  try {
    await action();
    dialog.close();
    $('#find').value = '';
    await refresh();
  } catch (error) {
    showError(error);
  } finally {
    $('#save').disabled = false;
  }
};
$('#auth').onsubmit = (e) => {
  e.preventDefault();
  token = $('#key').value.trim();
  connect().catch(showError);
};
$('#cancel').onclick = () => dialog.close();
$('#logout').onclick = logout;
$('#find').oninput = render;
$('#refresh').onclick = () => refresh().catch(showError);
$('#add').onclick = () => ({ shares: newShare, sites: publish, files: upload })[tab]();
$('#host').onclick = () => {
  modal(
    '连接信息',
    '<small>在 Ash 的「设置 → Ash Cloud」中选择此服务器。分享、站点和文件共用一个地址，管理站点和文件需要另填管理密钥。</small>',
    '',
    null,
  );
  entry('服务器  ' + info.origin, copyButton(info.origin));
  entry('私有分享  ' + info.privateOrigin, copyButton(info.privateOrigin));
  const settings = JSON.stringify(
    { 'ashCloud.serverUrl': info.origin },
    null,
    2,
  );
  fields.append(
    button(
      '复制 Ash Cloud 设置',
      async () => {
        await navigator.clipboard.writeText(settings);
        dialog.close();
        toast('已复制设置');
      },
      'secondary',
    ),
  );
};
for (const b of document.querySelectorAll('nav button')) {
  b.onclick = () => {
    tab = b.dataset.tab;
    $('#find').value = '';
    render();
    refresh().catch(showError);
  };
}
if (token) connect().catch(showError);
