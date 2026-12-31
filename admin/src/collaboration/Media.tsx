import { useEffect, useState } from 'react';
import {
  Activity,
  ArrowUpRight,
  Boxes,
  CheckCircle2,
  Cpu,
  Gauge,
  LoaderCircle,
  Network,
  Play,
  RadioTower,
  RefreshCw,
  RotateCw,
  Server,
  Settings2,
  Users,
} from 'lucide-react';
import { api } from '../../api.js';
import { Address, Confirm, Dialog, Heading, IconBox, Panel, message, useApp } from '../ui';
import { Blank, Loading, manage, Metrics, State } from './common';
const modes = { always: '随 Cloud 常驻', onDemand: '按需启动', external: '外部服务', disabled: '未配置' };
const states = { online: '连接正常', unavailable: '连接失败', stopped: '未启动', disabled: '未配置' };
type Health = {
  mode: keyof typeof modes;
  state: keyof typeof states;
  editable: boolean;
  running: boolean | null;
  signal: string;
  api: string;
  rooms: number | null;
  participants: number | null;
  latency: number | null;
};
export function Media() {
  const { updated, status, go, open } = useApp();
  const [health, set] = useState<Health>(),
    [busy, loading] = useState(false),
    [error, fail] = useState(''),
    [last, time] = useState(''),
    [revision, check] = useState(0);
  useEffect(() => {
    let active = true;
    loading(true);
    api<Health>('admin/collaboration/media')
      .then((data) => {
        if (active) {
          set(data);
          fail('');
          time(new Date().toLocaleTimeString('zh-CN', { hour12: false }));
        }
      })
      .catch((e) => {
        if (active) {
          fail(message(e));
          set(undefined);
        }
      })
      .finally(() => {
        if (active) loading(false);
      });
    return () => {
      active = false;
    };
  }, [updated, revision]);
  if (!health) return <Loading error={error} />;
  const h = health;
  const ok = h.state === 'online',
    managed = h.mode === 'always' || h.mode === 'onDemand';
  const restart = h.running === true;
  function process() {
    const name = restart ? '重启' : '启动';
    open(
      <Confirm
        danger={restart}
        title={name + ' LiveKit'}
        label={name}
        run={async () => {
          await manage({ action: restart ? 'restart' : 'start' });
          return 'LiveKit 已' + name;
        }}
      >
        {restart
          ? '仅当没有媒体房间且能确认服务状态时才会重启。现有 Cloud 服务将保持在线。'
          : '立即启动本机媒体进程，不改变启动模式。'}
      </Confirm>,
    );
  }
  function mode() {
    open(
      <Dialog
        title="启动模式"
        submit={async (f) => {
          const always = f.get('mode') === 'always';
          if (always !== (h.mode === 'always'))
            await manage({ action: 'mode', always, previous: h.mode === 'always' });
          return '已保存启动模式';
        }}
      >
        <label>
          本机 LiveKit
          <select name="mode" defaultValue={h.mode}>
            <option value="always">随 Cloud 常驻</option>
            <option value="onDemand">按需启动</option>
          </select>
        </label>
        <p>常驻模式会自动启动并在异常退出后重试。切换至按需启动不会中断当前进程，下次由通话请求启动。</p>
      </Dialog>,
    );
  }
  return (
    <>
      <Heading title="媒体服务" hint="检查 LiveKit 管理接口、连接地址和本机进程。">
        <button className="primary" disabled={busy} onClick={() => check((v) => v + 1)}>
          <RefreshCw className={busy ? 'spin' : ''} />
          {busy ? '正在检测' : '检测连接'}
        </button>
      </Heading>
      {h.mode === 'disabled' ? (
        <Panel title="LiveKit">
          <Blank icon={RadioTower} title="尚未启用通话">
            在服务器的 collaboration.json 中配置 LiveKit，或设置 ASH_LIVEKIT_*
            环境变量并重启。媒体密钥仅保存在服务器上。
          </Blank>
        </Panel>
      ) : (
        <>
          <section className={'panel co-network ' + (ok ? '' : 'is-offline')}>
            <div className="co-headline">
              <div className="co-title">
                <IconBox icon={RadioTower} tone="blue" />
                <div>
                  <h2>LiveKit</h2>
                  <small>{modes[h.mode]}</small>
                </div>
              </div>
              <State tone={ok ? 'green' : 'amber'}>{states[h.state]}</State>
            </div>
            <div className="co-route">
              <div>
                <Server />
                <b>Ash Cloud</b>
                <small>协作服务</small>
              </div>
              <span>
                <i />
                {busy ? <LoaderCircle className="spin" /> : ok ? <CheckCircle2 /> : <Activity />}
                <i />
              </span>
              <div>
                <Network />
                <b>LiveKit API</b>
                <small>{ok ? '已通过鉴权' : '未连接'}</small>
              </div>
            </div>
            <div className="co-stamp">上次检测 {last} · 管理接口检测不包含客户端音视频传输</div>
          </section>
          <Metrics
            items={[
              ['媒体房间', h.rooms, Boxes],
              ['在线参与者', h.participants, Users],
              ['接口响应', h.latency == null ? '—' : h.latency === 0 ? '< 0.1 ms' : h.latency + ' ms', Gauge],
            ]}
          />
          <div className="grid2">
            <Panel
              title="连接地址"
              action={
                <button className="textlink" onClick={() => go('calls')}>
                  查看通话
                  <ArrowUpRight />
                </button>
              }
            >
              <Address name="客户端信令服务" value={h.signal} />
              <Address name="LiveKit 管理接口" value={h.api} />
              {status?.collaboration.proxyOrigin && (
                <Address name="协作代理地址" value={status.collaboration.proxyOrigin} />
              )}
            </Panel>
            <Panel
              title="运行设置"
              action={
                h.editable && (
                  <button className="textlink" onClick={mode}>
                    <Settings2 />
                    修改模式
                  </button>
                )
              }
            >
              <div className="line">
                部署方式<b>{managed ? '本机托管' : '外部服务'}</b>
              </div>
              <div className="line">
                启动模式<b>{modes[h.mode]}</b>
              </div>
              {managed ? (
                <>
                  <div className="line">
                    <span className="co-title">
                      <Cpu />
                      媒体进程
                    </span>
                    <State tone={h.running ? 'green' : 'amber'}>
                      {h.running === null ? '更新中' : h.running ? '运行中' : '未启动'}
                    </State>
                  </div>
                  <div className="co-process">
                    <button
                      onClick={process}
                      disabled={busy || h.running === null || (restart && (!ok || h.rooms !== 0))}
                    >
                      {restart ? <RotateCw /> : <Play />}
                      {restart ? '重启进程' : '启动进程'}
                    </button>
                    <small>{restart ? '仅允许在没有房间时重启' : '启动后可再次检测连接'}</small>
                  </div>
                </>
              ) : (
                <p className="co-description">请在外部 LiveKit 主机上管理进程。</p>
              )}
            </Panel>
          </div>
        </>
      )}
    </>
  );
}
