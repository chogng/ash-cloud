import { useEffect, useState } from 'react';
import { MonitorSmartphone, Search, QrCode, History, File, Globe2, Link2, Settings2 } from 'lucide-react';
import { api } from '../api.js';
import {
  Address,
  Confirm,
  Copy,
  Dialog,
  Empty,
  Heading,
  IconBox,
  Pager,
  Panel,
  fmt,
  json,
  message,
  useApp,
} from './ui';
import { actionNames, actors } from './labels';
import type { AuditPage, Device, Entry } from './types';

export function Pair() {
  const { info, refresh } = useApp();
  const [invite, set] = useState<{ code: string; modules: string; deadline: number }>();
  const [busy, setBusy] = useState(false),
    [error, setError] = useState(''),
    [seconds, time] = useState(0),
    [finished, finish] = useState(false);
  useEffect(() => {
    if (!invite) return;
    let active = true;
    const interval = setInterval(async () => {
      const left = Math.ceil((invite.deadline - Date.now()) / 1000);
      if (left > 0) time(left);
      if (left > 0 && left % 3 !== 0) return;
      try {
        if (left > 0 && (await api<{ pending: boolean }>('admin/invite')).pending) return;
        if (active) {
          set(undefined);
          finish(true);
          void refresh();
        }
      } catch (e) {
        if (active) setError(message(e));
      }
    }, 1000);
    return () => {
      active = false;
      clearInterval(interval);
    };
  }, [invite, refresh]);
  async function issue() {
    setBusy(true);
    setError('');
    try {
      const data = await api<{ code: string; ttl: number; modules: string }>('admin/invite', 'POST');
      time(data.ttl);
      set({ ...data, deadline: Date.now() + data.ttl * 1000 });
      finish(false);
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(false);
    }
  }
  const side = Math.sqrt(invite?.modules.length || 0);
  return (
    <Dialog title="配对设备">
      {!info.origin.startsWith('https:') ? (
        <p>当前仅本机可访问。请在服务端使用局域网模式启动 Ash Cloud，再生成配对码。</p>
      ) : (
        <>
          {invite ? (
            <div className="invite">
              <svg
                viewBox={'-4 -4 ' + (side + 8) + ' ' + (side + 8)}
                role="img"
                aria-label="Ash 配对二维码"
                shapeRendering="crispEdges"
              >
                <rect x="-4" y="-4" width={side + 8} height={side + 8} fill="white" />
                <path
                  fill="black"
                  d={Array.from(invite.modules, (bit, i) =>
                    bit === '1' ? 'M' + (i % side) + ' ' + Math.floor(i / side) + 'h1v1h-1z' : '',
                  ).join('')}
                />
              </svg>
              <div className="line">
                <code>{invite.code}</code>
                <Copy mini label="复制配对码" value={invite.code} />
              </div>
              <p>
                一次有效 · 剩余 {Math.floor(seconds / 60)}:{String(seconds % 60).padStart(2, '0')}
              </p>
            </div>
          ) : (
            <p>
              {finished
                ? '配对码已使用或已失效，请查看设备列表。'
                : '配对将授予内容管理权限，请仅授权可信设备。生成新码会立即替换之前的配对码。'}
            </p>
          )}
          <p>
            在 Ash 的「设置 → Ash Cloud」中扫描二维码，或连接 <code>{info.origin}</code> 并输入配对码。
          </p>
          <button type="button" className="primary" disabled={busy} onClick={issue}>
            <QrCode />
            {invite ? '重新生成' : '生成配对码'}
          </button>
          {invite && (
            <button
              type="button"
              disabled={busy}
              onClick={async () => {
                try {
                  await api('admin/invite', 'DELETE');
                  set(undefined);
                  finish(true);
                } catch (e) {
                  setError(message(e));
                }
              }}
            >
              立即停用配对码
            </button>
          )}
        </>
      )}
      {error && <p role="alert">{error}</p>}
    </Dialog>
  );
}
function Enroll() {
  const { info } = useApp();
  if (!info.origin.startsWith('https:')) {
    return (
      <Dialog title="添加执行设备">
        <p>请先在服务端启用局域网模式。</p>
      </Dialog>
    );
  }
  return (
    <Dialog
      title="添加执行设备"
      label="生成设备码"
      submit={async (fields) => {
        const account = String(fields.get('account'));
        const name = String(fields.get('name'));
        const invite = await json<{ code: string; ttl: number }>('pair/device-code', { account, name });
        return <EnrollCode account={account} name={name} {...invite} />;
      }}
    >
      <p>两台电脑填写相同的 Cloud 账户名，各自使用不同的设备名。配对后，仍需在目标电脑上授权才能运行命令。</p>
      <label>
        Cloud 账户名
        <input
          name="account"
          required
          maxLength={32}
          pattern="[a-z0-9][a-z0-9._\-]*"
          placeholder="例如 studio"
          autoComplete="off"
        />
      </label>
      <label>
        设备名
        <input
          name="name"
          required
          maxLength={31}
          pattern="[a-z0-9][a-z0-9._\-]*"
          placeholder="例如 mac 或 win"
          autoComplete="off"
        />
      </label>
      <small>以小写字母或数字开头，可用点、连字符和下划线。生成新码会替换待用的配对码。</small>
    </Dialog>
  );
}

function EnrollCode({
  account,
  name,
  code,
  ttl,
}: {
  account: string;
  name: string;
  code: string;
  ttl: number;
}) {
  const { info, refresh } = useApp();
  const [active, setActive] = useState(true);
  const [error, setError] = useState('');
  useEffect(() => {
    let disposed = false;
    const deadline = Date.now() + ttl * 1000;
    const timer = setInterval(async () => {
      try {
        if (Date.now() < deadline && (await api<{ pending: boolean }>('admin/invite')).pending) return;
        if (disposed) return;
        clearInterval(timer);
        setActive(false);
        void refresh();
      } catch (err) {
        if (!disposed) setError(message(err));
      }
    }, 2000);
    return () => {
      disposed = true;
      clearInterval(timer);
    };
  }, [refresh, ttl]);
  return (
    <Dialog title="连接执行设备">
      {active ? (
        <>
          <p>
            在 {account} 的 {name} 上打开 Ash「设置 → Ash Cloud → 远程执行 → 添加设备」，填写服务地址和设备码。设备码仅可使用一次，5 分钟内有效。
          </p>
          <Address name="服务地址" value={info.origin} />
          <Address name="设备码" value={code} />
          <details>
            <summary>改用命令行连接</summary>
            <Address name="连接命令" value={'ash-cloud device connect ' + info.origin} />
          </details>
          <button
            type="button"
            onClick={async () => {
              try {
                await api('admin/invite', 'DELETE');
                setActive(false);
              } catch (err) {
                setError(message(err));
              }
            }}
          >
            停用待用配对码
          </button>
        </>
      ) : (
        <p>设备码已使用或已失效，请在设备列表中查看连接结果。</p>
      )}
      {error && <p role="alert">{error}</p>}
    </Dialog>
  );
}

function ExecutionGuide({ target, devices }: { target: Device; devices: Device[] }) {
  const controllers = devices.filter((d) => d.account === target.account && d.id !== target.id);
  const [id, choose] = useState(target.execution?.controller || controllers[0]?.id);
  const selected = controllers.find((d) => d.id === id);
  const platform = target.execution ? ' --os ' + target.execution.os : '';
  return (
    <Dialog title="远程执行">
      {!selected ? (
        <p>请再添加一台属于 {target.account} 的执行设备，作为发起端。</p>
      ) : (
        <>
          <label>
            发起设备
            <select value={id} onChange={(event) => choose(event.target.value)}>
              {controllers.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.deviceName} · {d.id.slice(0, 8)}
                </option>
              ))}
            </select>
          </label>
          <p>
            在 {target.deviceName} 打开 Ash「设置 → Ash Cloud → 远程执行」，点击「允许设备」，选择 {selected.deviceName} 并核对设备 ID。
          </p>
          <Address name="发起设备 ID" value={selected.id} />
          <p>授权后，{selected.deviceName} 可用当前系统用户的权限执行任意命令，直到撤销授权。请只允许可信的设备。</p>
          <p>在 {selected.deviceName} 的「执行环境」中选择 {target.deviceName}，即可运行命令、测试 Git 项目或查看最近任务。</p>
          <details>
            <summary>使用命令行临时授权和测试</summary>
            <p>
              在 {target.deviceName} 上核对设备 ID 后运行授权命令。{selected.deviceName}{' '}
              将能以当前系统用户身份执行任意命令。此处按 Ctrl+C 会停止授权、终止任务并清除日志。
            </p>
            <Address name="授权命令" value={'ash-cloud device serve --allow ' + selected.id} />
            <p>在 {selected.deviceName} 的项目目录中运行以下命令。测试会使用临时副本，默认跳过未跟踪的文件。</p>
            <Address
              name="检查环境"
              value={'ash-cloud device exec ' + target.deviceName + platform + ' -- git --version'}
            />
            <Address
              name="运行测试"
              value={'ash-cloud device test ' + target.deviceName + platform + ' -- cargo test --locked'}
            />
            <Address name="查看任务" value={'ash-cloud device jobs ' + target.deviceName} />
            <p>
              发起端断开后，已启动的任务会继续运行。重连后用{' '}
              <code>ash-cloud device resume {target.deviceName} 任务ID</code> 取回日志和退出码。
            </p>
          </details>
        </>
      )}
    </Dialog>
  );
}

function useDevices() {
  const { updated } = useApp();
  const [devices, set] = useState<Device[]>([]),
    [problem, error] = useState(''),
    [busy, loading] = useState(true);
  useEffect(() => {
    let active = true;
    async function load() {
      const rows = new Map<string, Device>();
      for (let offset = 0; active; offset += 100) {
        const batch = await api<Device[]>('admin/devices?limit=100&offset=' + offset);
        for (const d of batch) rows.set(d.id, d);
        if (batch.length < 100) break;
      }
      if (active) {
        set([...rows.values()]);
        error('');
      }
    }
    void load()
      .catch((e) => {
        if (active) error(message(e));
      })
      .finally(() => {
        if (active) loading(false);
      });
    return () => {
      active = false;
    };
  }, [updated]);
  return { devices, problem, busy };
}
const name = (d: Device) => d.label || '未命名设备 · ' + d.id.slice(0, 8);
export function Devices() {
  const { open, go } = useApp();
  const { devices, problem, busy } = useDevices();
  const [query, search] = useState(''),
    [page, setPage] = useState(0);
  const rows = devices.filter((d) =>
    (name(d) + ' ' + d.id + ' ' + (d.account || '') + ' ' + (d.deviceName || ''))
      .toLowerCase()
      .includes(query.trim().toLowerCase()),
  );
  const current = Math.max(0, Math.min(page, Math.ceil(rows.length / 25) - 1));
  return (
    <>
      <Heading title="设备管理" hint="内容管理和远程执行使用独立的配对权限。">
        <div className="controls">
          <button onClick={() => open(<Enroll />)}>
            <MonitorSmartphone />
            添加执行设备
          </button>
          <button className="primary" onClick={() => open(<Pair />)}>
            <QrCode />
            配对设备
          </button>
        </div>
      </Heading>
      <section className="panel">
        <div className="toolbar">
          <label className="search">
            <Search />
            <input
              aria-label="搜索设备"
              type="search"
              placeholder="搜索名称或设备 ID"
              onChange={(e) => {
                search(e.target.value);
                setPage(0);
              }}
            />
          </label>
          <small>共 {rows.length} 台</small>
        </div>
        {problem ? (
          <p role="alert">{problem}</p>
        ) : busy ? (
          <p>正在加载…</p>
        ) : !rows.length ? (
          <Empty
            title={query ? '没有匹配项' : '尚未配对设备'}
            icon={MonitorSmartphone}
            hint="使用一次性配对码连接 Ash 客户端。"
          />
        ) : (
          rows.slice(current * 25, current * 25 + 25).map((d) => {
            const path = 'admin/devices/' + d.id;
            return (
              <div className="row device" key={d.id}>
                <IconBox icon={MonitorSmartphone} tone="purple" />
                <div className="meta">
                  <strong>{name(d)}</strong>
                  {d.account && (
                    <small>
                      执行设备 · {d.account} / {d.deviceName} ·{' '}
                      {d.execution
                        ? d.execution.os +
                          ' · 已授权 ' +
                          (devices.find((c) => c.id === d.execution?.controller)?.deviceName ||
                            d.execution.controller.slice(0, 8)) +
                          (d.execution.busy ? ' · 执行中' : ' · 就绪')
                        : '未开启执行'}
                    </small>
                  )}
                  <small>
                    {fmt(d.createdAt)} 配对 · {d.lastSeenAt ? fmt(d.lastSeenAt) + ' 使用' : '尚未使用'}
                  </small>
                  <code>{d.id}</code>
                </div>
                <div className="controls">
                  {d.account && (
                    <button onClick={() => open(<ExecutionGuide target={d} devices={devices} />)}>
                      远程执行
                    </button>
                  )}
                  <button onClick={() => go('audit', d.id)}>操作记录</button>
                  <button
                    onClick={() =>
                      open(
                        <Dialog
                          title="重命名设备"
                          submit={(f) => json(path, { label: String(f.get('label')).trim() }, 'PATCH')}
                        >
                          <label>
                            设备名称
                            <input name="label" required maxLength={64} defaultValue={d.label} />
                          </label>
                        </Dialog>,
                      )
                    }
                  >
                    重命名
                  </button>
                  <button
                    className="danger"
                    onClick={() =>
                      open(
                        <Confirm title="撤销设备授权" label="撤销授权" run={() => api(path, 'DELETE')}>
                          {d.account
                            ? '将移除设备 ' + d.account + '/' + d.deviceName + ' 并中断相关的远程执行连接。'
                            : '“' + name(d) + '”将失去内容管理权限，已发布的链接和站点继续可用。'}
                        </Confirm>,
                      )
                    }
                  >
                    撤销授权
                  </button>
                </div>
              </div>
            );
          })
        )}
        <Pager page={current} total={Math.ceil(rows.length / 25)} onChange={setPage} />
      </section>
    </>
  );
}
function target(e: Entry) {
  return (
    (e.target || (e.action.startsWith('share.') ? '私有分享' : '存储策略')) +
    (e.version ? ' · v' + e.version : '')
  );
}
export function Activity({ items, compact = false }: { items: Entry[]; compact?: boolean }) {
  if (!items.length) return <Empty title="暂无操作记录" icon={History} hint="已提交的操作会显示在这里。" />;
  return (
    <div className="activity">
      {items.map((e) => {
        const [icon, tone] = e.action.startsWith('file.')
          ? ([File, 'amber'] as const)
          : e.action.startsWith('share.')
            ? ([Link2, 'blue'] as const)
            : e.action.startsWith('device.')
              ? ([MonitorSmartphone, 'purple'] as const)
              : e.action.startsWith('policy.')
                ? ([Settings2, 'blue'] as const)
                : ([Globe2, 'green'] as const);
        return (
          <div className="row" key={e.id}>
            <IconBox icon={icon} tone={tone} />
            <div className="meta">
              <strong>
                {actionNames[e.action] || e.action} <em>{actors[e.actor] || e.actor}</em>
              </strong>
              <small title={target(e)}>{target(e)}</small>
              {!compact && e.deviceId && <code>设备 {e.deviceId}</code>}
            </div>
            <time>{fmt(e.createdAt).slice(compact ? 5 : 0)}</time>
          </div>
        );
      })}
    </div>
  );
}
export function Audit({ device }: { device: string }) {
  const { updated } = useApp(),
    { devices, problem } = useDevices();
  const [from, start] = useState(''),
    [to, end] = useState(''),
    [id, filter] = useState(device);
  const [cursors, move] = useState<number[]>([]),
    [data, set] = useState<AuditPage>(),
    [error, fail] = useState('');
  useEffect(() => {
    set(undefined);
  }, [from, to, id, cursors]);
  const invalid = !!(from && to && from > to) || !!(id && !/^[0-9a-f]{32}$/.test(id));
  useEffect(() => {
    let active = true;
    fail('');
    if (invalid) return;
    const q = new URLSearchParams({ limit: '25' });
    if (id) q.set('device', id);
    if (from) q.set('from', String(new Date(from + 'T00:00').getTime()));
    if (to) {
      const next = new Date(to + 'T00:00');
      next.setDate(next.getDate() + 1);
      q.set('until', String(next.getTime()));
    }
    if (cursors.length) q.set('before', String(cursors.at(-1)));
    api<AuditPage>('admin/audit?' + q)
      .then((r) => {
        if (active) set(r);
      })
      .catch((e) => {
        if (active) fail(message(e));
      });
    return () => {
      active = false;
    };
  }, [from, to, id, updated, cursors, invalid]);
  return (
    <>
      <Heading title="操作审计" hint="按本地时间筛选最近 10,000 条已提交的操作，包含系统清理记录。" />
      <Panel
        title="操作记录"
        action={
          <button
            className="soft"
            onClick={() => {
              filter('');
              start('');
              end('');
              move([]);
              history.replaceState(null, '', '#audit');
            }}
          >
            重置筛选
          </button>
        }
      >
        <div className="filters">
          <label>
            设备
            <input
              list="device-options"
              placeholder="全部设备或完整设备 ID"
              value={id}
              onChange={(e) => {
                filter(e.target.value.trim());
                move([]);
              }}
            />
          </label>
          <datalist id="device-options">
            {devices.map((d) => (
              <option key={d.id} value={d.id}>
                {name(d)}
              </option>
            ))}
          </datalist>
          <label>
            开始日期
            <input
              type="date"
              value={from}
              onChange={(e) => {
                start(e.target.value);
                move([]);
              }}
            />
          </label>
          <label>
            结束日期
            <input
              type="date"
              value={to}
              onChange={(e) => {
                end(e.target.value);
                move([]);
              }}
            />
          </label>
        </div>
        {problem && <p role="alert">{problem}</p>}
        {invalid ? (
          <p role="alert">请检查日期顺序，并使用完整的 32 位设备 ID。</p>
        ) : error ? (
          <p role="alert">{error}</p>
        ) : data ? (
          <Activity items={data.items} />
        ) : (
          <p>正在加载…</p>
        )}
        {(cursors.length > 0 || data?.nextBefore) && (
          <div className="pager">
            <button disabled={!cursors.length} onClick={() => move(cursors.slice(0, -1))}>
              上一页
            </button>
            第 {cursors.length + 1} 页
            <button
              disabled={!data?.nextBefore}
              onClick={() => data?.nextBefore && move([...cursors, data.nextBefore])}
            >
              下一页
            </button>
          </div>
        )}
      </Panel>
    </>
  );
}
