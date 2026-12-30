import { api } from './api.js';
import {
  $,
  button,
  confirmAction,
  copyButton,
  date,
  dialog,
  el,
  entry,
  expires,
  icon,
  lifetime,
  modal,
  size,
  toast,
} from './ui.js';

export function content(sites, maxBytes, refresh) {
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
        if (!site && sites.some((s) => s.name === slug)) throw new Error('站点已存在，请从列表选择更新。');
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
        if (total > maxBytes || count > 2048) throw new Error('站点超过上传限制。');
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
        if (file.size > maxBytes) throw new Error('文件超过 64 MiB。');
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
  function row(item, tab, glyph) {
    const result = el('div', null, 'row');
    const mark = el('div', null, 'mark');
    mark.append(icon(glyph));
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
  return { newShare, publish, upload, row };
}
