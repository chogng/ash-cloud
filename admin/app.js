import { api, authenticate, logout, pullCatalog, remember, session } from './api.js';
import {
  $,
  bindEditor,
  button,
  copyButton,
  dialog,
  el,
  entry,
  fields,
  icon,
  modal,
  showError,
  toast,
} from './ui.js';
import { deviceRow, storage } from './devices.js';
import { content } from './content.js';

let info, status, actions, snapshot;
let tab = 'shares';
let catalog = { shares: [], sites: [], files: [], devices: [] };
let sequence = 0;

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
  devices: [
    'devices',
    '',
    '还没有配对设备',
    '在服务器运行 ash-cloud pair，然后用 Ash 扫码或输入配对码。',
    '撤销授权后，该设备需要重新配对才能管理内容。已发布的链接和站点继续可用。',
  ],
  files: [
    'files',
    '上传文件',
    '还没有文件',
    '上传后只有管理员能下载。需要分享时再创建链接。',
    '撤销链接只会停止新的下载，原文件仍然保留。',
  ],
};
function reset() {
  ++sequence;
  tab = 'shares';
  info = status = actions = snapshot = undefined;
  catalog = { shares: [], sites: [], files: [], devices: [] };
  $('#storage').replaceChildren();
  $('#storage').hidden = true;
  $('#find').value = '';
  fields.replaceChildren();
  dialog.close();
  $('#console').hidden = true;
  $('#login').hidden = false;
  $('#items').replaceChildren();
  $('#key').value = '';
  $('#key').focus();
}
async function refresh() {
  const request = ++sequence;
  const local = info.localAdmin;
  const [next, devices, metrics] = await Promise.all([
    pullCatalog(snapshot),
    local ? api('admin/devices') : [],
    local && tab === 'devices' ? api('admin/status') : null,
  ]);
  if (request !== sequence) return false;
  snapshot = next;
  catalog = { ...snapshot.data, devices };
  status = metrics;
  actions = content(catalog.sites, info.maxBytes, refresh);
  render();
  return true;
}
async function connect() {
  $('#warning').textContent = '';
  info = await api('info');
  if (!(await refresh())) return;
  remember();
  $('#key').value = '';
  $('#host').textContent = new URL(info.origin).host;
  $('#login').hidden = true;
  $('#console').hidden = false;
}
function render() {
  const [glyph, create, empty, hint, foot] = labels[tab];
  for (const b of document.querySelectorAll('nav button')) {
    b.hidden = b.dataset.tab === 'devices' && !info.localAdmin;
    b.classList.toggle('active', b.dataset.tab === tab);
    b.setAttribute('aria-pressed', String(b.dataset.tab === tab));
    b.querySelector('span').textContent = catalog[b.dataset.tab].length;
  }
  $('#add').hidden = tab === 'devices';
  storage(tab === 'devices' ? status : null);
  $('#add span').textContent = create;
  $('#foot').textContent = foot;
  const q = $('#find').value.toLowerCase().trim();
  const rows = catalog[tab].filter((item) =>
    (tab === 'devices' ? item.id + ' ' + item.label : item.name || item.title).toLowerCase().includes(q),
  );
  const items = $('#items');
  items.replaceChildren(
    ...rows.map((item) => (tab === 'devices' ? deviceRow(item) : actions.row(item, tab, glyph))),
  );
  if (!rows.length) {
    const block = el('div', null, 'empty');
    const mark = el('div', null, 'mark');
    mark.append(icon(q ? 'search' : glyph));
    block.append(mark, el('h2', q ? '没有匹配项' : empty), el('small', q ? '尝试其他关键词。' : hint));
    items.append(block);
  }
}
bindEditor(refresh);
$('#auth').onsubmit = (e) => {
  e.preventDefault();
  authenticate($('#key').value.trim());
  connect().catch(showError);
};
$('#logout').onclick = logout;
$('#find').oninput = render;
$('#refresh').onclick = () => refresh().catch(showError);
$('#add').onclick = () =>
  ({ shares: actions.newShare, sites: actions.publish, files: actions.upload })[tab]();
$('#host').onclick = () => {
  modal(
    '连接信息',
    '<small>在服务端运行 ash-cloud pair 获取一次性配对码。在 Ash 桌面端的「设置 → Ash Cloud」中选择此局域网服务器，输入配对码即可使用分享、站点和文件。</small>',
    '',
    null,
  );
  entry('服务器  ' + info.origin, copyButton(info.origin));
  entry('私有分享  ' + info.privateOrigin, copyButton(info.privateOrigin));
  const settings = JSON.stringify({ 'ashCloud.serverUrl': info.origin }, null, 2);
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
if (session(reset)) connect().catch(showError);
