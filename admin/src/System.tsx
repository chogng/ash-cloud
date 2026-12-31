import { useEffect, useState } from 'react';
import {
  Archive,
  CheckCircle2,
  Database,
  HardDrive,
  LoaderCircle,
  Plus,
  ShieldCheck,
  TriangleAlert,
} from 'lucide-react';
import { api, logout } from '../api.js';
import type { Maintenance, Policy } from './types';
import {
  Address,
  Confirm,
  Connection,
  Copy,
  Empty,
  Heading,
  IconBox,
  Panel,
  fmt,
  json,
  message,
  size,
  useApp,
} from './ui';
import { Storage } from './Overview';

const jobs = { check: '健康检查', backup: '创建备份', verify: '校验备份', restore: '恢复备份' };
type Job = keyof typeof jobs;
function Report({ job }: { job: NonNullable<Maintenance['job']> }) {
  const data = job.result;
  const failed = job.state === 'failed',
    pending = job.state === 'running';
  return (
    <div className={'report' + (failed ? ' failure' : '')} role="status">
      {failed ? <TriangleAlert /> : pending ? <LoaderCircle className="spin" /> : <CheckCircle2 />}
      <div>
        <strong>
          {jobs[job.action]}
          {failed ? '失败' : pending ? '进行中' : '完成'}
        </strong>
        <small>
          {fmt(job.finishedAt || job.startedAt)} {data?.id && ' · ' + data.id.slice(0, 8)}
        </small>
        {failed && <p>请检查服务器日志、磁盘空间和数据完整性。原数据库未被替换。</p>}
        {data?.version && (
          <p>
            数据库 v{data.version} 完整性检查通过，已核对 {data.bodies} 份分享正文和 {data.blobs}{' '}
            个文件或站点对象。
          </p>
        )}
        {data?.path && (
          <>
            <p>
              已恢复到独立目录。当前实例仍在运行。切换前请停服，将新目录用于启动命令的 --data-dir
              参数，并复核设备授权。
            </p>
            <Address name="恢复目录" value={data.path} />
          </>
        )}
      </div>
    </div>
  );
}
export function DatabasePage() {
  const { status, updated, open, refresh } = useApp();
  const [data, set] = useState<Maintenance>(),
    [problem, fail] = useState(''),
    [nonce, reload] = useState(0),
    [posting, post] = useState(false);
  const loading = posting || data?.job?.state === 'running';
  useEffect(() => {
    let active = true,
      timer: number;
    async function load() {
      try {
        const result = await api<Maintenance>('admin/maintenance');
        if (!active) return;
        fail('');
        set(result);
        if (result.job?.state === 'running') timer = window.setTimeout(load, 1200);
      } catch (err) {
        if (active) fail(message(err));
      }
    }
    void load();
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [updated, nonce]);
  async function start(action: Job, id?: string) {
    post(true);
    try {
      const job = await json<Maintenance['job']>('admin/maintenance', { action, id });
      set((prev) => prev && { ...prev, job });
      reload((n) => n + 1);
      return '任务已提交';
    } finally {
      post(false);
    }
  }
  if (!status) return null;
  const { usage: u } = status;
  return (
    <>
      <Heading title="数据库" hint="在服务器上检查数据完整性，创建和验证本机备份。">
        <button
          className="primary"
          disabled={loading || !data}
          onClick={() => start('check').catch((e) => fail(message(e)))}
        >
          <ShieldCheck />
          运行健康检查
        </button>
      </Heading>
      {problem && (
        <div className="warning" role="alert">
          {problem}
          <button onClick={() => void refresh()}>重试</button>
        </div>
      )}
      {data?.job && <Report job={data.job} />}
      <div className="grid2">
        <Storage />
        <Panel title="数据库信息">
          <div className="line">
            <Database />
            当前架构<b>SQLite · v{status.schemaVersion}</b>
          </div>
          <div className="line">
            <HardDrive />
            磁盘可用<b>{size(u.availableBytes)}</b>
          </div>
          <div className="line">
            有效分享配额
            <b>
              {size(u.logicalShareBytes)} / {size(u.shareLimitBytes)}
            </b>
          </div>
          <div className="line">
            磁盘预留<b>{size(status.policy.reserveMiB * 1024 ** 2)}</b>
          </div>
        </Panel>
      </div>
      <Panel
        title="本机备份"
        cls="block"
        action={
          <button
            disabled={loading || !data}
            onClick={() =>
              open(
                <Confirm title="创建本机备份" danger={false} label="创建备份" run={() => start('backup')}>
                  将备份并校验内容库、协作库、凭据和证书。备份占用服务器磁盘空间，请妥善保管，定期移至安全位置。
                </Confirm>,
              )
            }
          >
            <Plus />
            创建备份
          </button>
        }
      >
        {data && (
          <div className="path">
            <code>{data.directory}</code>
            <Copy mini value={data.directory} label="复制目录" />
          </div>
        )}
        {data && !data.backups.length && (
          <Empty title="暂无控制台备份" hint="此处只显示 Web 控制台创建的快照。" icon={Archive} />
        )}
        {data?.backups.map((b) => (
          <div className="row" key={b.id}>
            <IconBox icon={Archive} />
            <div className="meta">
              <strong>
                {b.createdAt ? fmt(b.createdAt) : '备份清单异常'} ·{' '}
                {b.bytes == null ? '数据文件缺失' : size(b.bytes)}
              </strong>
              <code>{b.id}</code>
            </div>
            <div className="controls">
              <button disabled={loading} onClick={() => start('verify', b.id).catch((e) => fail(message(e)))}>
                校验
              </button>
              <button
                disabled={loading}
                onClick={() =>
                  open(
                    <Confirm
                      title="恢复到新目录"
                      label="校验并恢复"
                      danger={false}
                      run={() => start('restore', b.id)}
                    >
                      备份 {b.id.slice(0, 8)}{' '}
                      将在校验通过后写入服务器的新目录。当前实例不会被覆盖或自动切换。旧备份可能包含已撤销的授权和链接。
                    </Confirm>,
                  )
                }
              >
                恢复副本
              </button>
            </div>
          </div>
        ))}
      </Panel>
      <Panel cls="block" title="迁移记录">
        {[...status.migrations].reverse().map((m) => (
          <div className="line" key={m.version}>
            <span className="pill muted">v{m.version}</span>
            <code>{m.name}</code>
            <time>{fmt(m.appliedAt)}</time>
          </div>
        ))}
      </Panel>
    </>
  );
}

const policyFields = [
  ['limitMiB', '总容量上限（MiB）', 1, 2147483647],
  ['reserveMiB', '磁盘预留（MiB）', 0, 2147483647],
  ['keepVersions', '每站保留最近版本数', 0, 1000000],
  ['maxAgeDays', '历史版本保留天数', 0, 36500],
] as const;
function StorageForm({ policy }: { policy: Policy }) {
  const { open, notify } = useApp();
  return (
    <Panel title="存储与清理策略">
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const fields = new FormData(e.currentTarget);
          const patch: Partial<Policy> = {};
          for (const [key] of policyFields) {
            const value = Number(fields.get(key));
            if (value !== policy[key]) patch[key] = value;
          }
          if (!Object.keys(patch).length) {
            notify('设置没有变化');
            return;
          }
          open(
            <Confirm
              title="更新存储策略"
              label="确认保存"
              danger={false}
              run={() => json('admin/policy', patch, 'PATCH')}
            >
              {policyFields
                .filter(([k]) => k in patch)
                .map(([k, title]) => (
                  <div className="line" key={k}>
                    {title}
                    <b>
                      {policy[k]} → {patch[k]}
                    </b>
                  </div>
                ))}
              <p>启用保留限制后，超出数量或天数的历史版本将在发布或定期清理时永久删除。请先备份重要数据。</p>
            </Confirm>,
          );
        }}
      >
        <div className="policy">
          {policyFields.map(([key, label, min, max]) => (
            <label key={key}>
              {label}
              <input type="number" required name={key} defaultValue={policy[key]} min={min} max={max} />
            </label>
          ))}
        </div>
        <p>容量按去重后的内容计算。版本数量和保留天数填 0 可分别关闭限制。当前版本和最新版本始终保留。</p>
        <button className="primary">保存策略</button>
      </form>
    </Panel>
  );
}
function Security() {
  const { info, open, updated, notify } = useApp();
  const [timeout, change] = useState(localStorage.getItem('ash-idle') || '30');
  const [pending, set] = useState<boolean>(),
    [error, fail] = useState('');
  useEffect(() => {
    let active = true;
    if (info.localAdmin)
      api<{ pending: boolean }>('admin/invite')
        .then((r) => {
          if (active) set(r.pending);
        })
        .catch((e) => {
          if (active) fail(message(e));
        });
    return () => {
      active = false;
    };
  }, [info, updated]);
  return (
    <Panel title="登录与安全">
      <label>
        自动退出
        <select
          value={timeout}
          onChange={(e) => {
            const v = e.target.value;
            localStorage.setItem('ash-idle', v);
            change(v);
            notify('自动退出设置已保存');
          }}
        >
          {['5', '15', '30', '60', '0'].map((v) => (
            <option value={v} key={v}>
              {v === '0' ? '不自动退出' : '闲置 ' + v + ' 分钟后'}
            </option>
          ))}
        </select>
      </label>
      <p>此偏好仅用于当前浏览器，退出将清除当前标签页保存的密钥。</p>
      <div className="line">
        当前权限<b>{info.localAdmin ? '本机管理员' : '内容管理员'}</b>
      </div>
      {info.localAdmin && info.origin.startsWith('https:') && (
        <div className="line">
          一次性配对码
          {pending ? (
            <button
              className="danger"
              onClick={() =>
                open(
                  <Confirm title="停用配对码" label="停用" run={() => api('admin/invite', 'DELETE')}>
                    所有尚未使用的配对码将失效，已授权设备不受影响。
                  </Confirm>,
                )
              }
            >
              停用配对码
            </button>
          ) : (
            <b>{pending === false ? '无待用码' : '查询中'}</b>
          )}
        </div>
      )}
      {error && <p role="alert">{error}</p>}
      <button onClick={logout}>退出登录</button>
    </Panel>
  );
}
export function Settings() {
  const { info, status, open, go } = useApp();
  return (
    <>
      <Heading title="系统设置" hint="管理服务器连接、存储策略和此浏览器的安全偏好。" />
      <div className="grid2 settings">
        <div>
          {status && <StorageForm key={JSON.stringify(status.policy)} policy={status.policy} />}
          <Panel
            title="服务器连接"
            action={
              <button className="textlink" onClick={() => open(<Connection />)}>
                连接信息
              </button>
            }
          >
            <Address name="服务地址" value={info.origin} />
            <Address name="私有分享" value={info.privateOrigin} />
          </Panel>
        </div>
        <div>
          <Security />
          {status && (
            <Panel
              title="协作服务"
              action={
                <button className="textlink" onClick={() => go('media')}>
                  媒体诊断
                </button>
              }
            >
              <Address name="协作地址" value={status.collaboration.origin} />
              {status.collaboration.proxyOrigin && (
                <Address name="协作代理地址" value={status.collaboration.proxyOrigin} />
              )}
              <div className="line">
                频道与文档
                <button className="textlink" onClick={() => go('channels')}>
                  管理空间
                </button>
              </div>
              <div className="line">
                LiveKit 通话
                <b>
                  {
                    {
                      disabled: '未配置',
                      external: '外部服务',
                      onDemand: '本机按需启动',
                      always: '随 Ash Cloud 常驻',
                    }[status.collaboration.media]
                  }
                </b>
              </div>
              {(status.collaboration.media === 'onDemand' || status.collaboration.media === 'always') && (
                <div className="line">
                  本机媒体进程
                  <b>
                    {status.collaboration.mediaRunning === null
                      ? '状态更新中'
                      : status.collaboration.mediaRunning
                        ? '运行中'
                        : status.collaboration.media === 'always'
                          ? '等待重启'
                          : '等待通话'}
                  </b>
                </div>
              )}
              <p>创建空间时，在服务器上运行以下命令获取协作密钥。其他成员通过邀请加入。</p>
              <Address name="查看协作密钥" value="ash-cloud collaboration-token" />
            </Panel>
          )}
        </div>
      </div>
    </>
  );
}
