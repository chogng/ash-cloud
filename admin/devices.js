import { api } from './api.js';
import { $, button, confirmAction, date, el, entry, icon, modal, size, toast } from './ui.js';

export function deviceRow(device) {
  const { id, label, createdAt, lastSeenAt } = device;
  const name = label || '未命名设备 · ' + id.slice(0, 8);
  const path = 'admin/devices/' + id;
  const row = el('div', null, 'row');
  const mark = el('div', null, 'mark');
  mark.append(icon('devices'));
  const meta = el('div', null, 'summary');
  const seen = lastSeenAt ? '最近使用 ' + date(lastSeenAt) : '尚未使用';
  const heading = el('strong', name);
  heading.title = name;
  meta.append(heading, el('small', '配对时间 ' + date(createdAt) + ' · ' + seen), el('code', id));
  const actions = el('div', null, 'actions');
  actions.append(
    button('重命名', () => {
      modal(
        '重命名设备',
        '<label>设备名称<input id="device-name" maxlength="64" required autofocus></label>',
        '保存',
        async () => {
          const label = $('#device-name').value.trim();
          if (!label) throw new Error('请输入设备名称。');
          await api(path, 'PATCH', JSON.stringify({ label }), { 'Content-Type': 'application/json' });
          toast('设备名称已保存');
        },
      );
      $('#device-name').value = label;
    }),
    button(
      '撤销授权',
      () =>
        confirmAction(
          '撤销设备授权',
          '“' + name + '”将失去内容管理权限。其他设备不受影响。',
          '撤销授权',
          async () => {
            await api(path, 'DELETE');
            toast('已撤销设备授权');
          },
        ),
      'danger',
    ),
  );
  row.append(mark, meta, actions);
  return row;
}

function history(status) {
  modal(
    '数据库迁移记录',
    '<small>旧版数据库没有记录迁移时间。升级前请先停服并备份整个数据目录。</small>',
    '',
    null,
  );
  for (const step of status.migrations) {
    const when = step.appliedAt ? new Date(step.appliedAt).toLocaleString('zh-CN') : '旧版已应用';
    entry(step.name, el('small', when));
  }
}

export function storage(status) {
  const section = $('#storage');
  section.hidden = !status;
  section.replaceChildren();
  if (!status) return;
  const { usage } = status;
  const quota = el('div');
  quota.append(
    el('small', '分享配额'),
    el('strong', size(usage.logicalShareBytes) + ' / ' + size(usage.shareLimitBytes)),
  );
  const bodies = el('div');
  bodies.append(el('small', '分享正文去重后'), el('strong', size(usage.storedShareBytes)));
  const blobs = el('div');
  blobs.append(el('small', '站点与文件去重后'), el('strong', size(usage.blobBytes)));
  const schema = el('div');
  schema.append(
    el('small', '数据库 v' + status.schemaVersion),
    button('迁移记录', () => history(status)),
  );
  section.append(quota, bodies, blobs, schema);
}
