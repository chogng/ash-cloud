const $ = (selector) => document.querySelector(selector);
const dialog = $('dialog');
const fields = $('#fields');
let timer, action;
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
  const unit = Math.min(3, Math.floor(Math.log2(n) / 10));
  return Number((n / 1024 ** unit).toFixed(1)) + ' ' + ['B', 'KiB', 'MiB', 'GiB'][unit];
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
function bindEditor(refresh) {
  $('#cancel').onclick = () => dialog.close();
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
}

export {
  $,
  dialog,
  fields,
  lifetime,
  date,
  expires,
  size,
  el,
  icon,
  button,
  toast,
  showError,
  copyButton,
  modal,
  confirmAction,
  entry,
  bindEditor,
};
