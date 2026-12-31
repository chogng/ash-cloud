import {
  Activity,
  AudioLines,
  CalendarDays,
  ChevronRight,
  FileText,
  Hash,
  History,
  MonitorSmartphone,
  Phone,
  PhoneCall,
  RadioTower,
  Timer,
  Users,
} from 'lucide-react';
import { Confirm, Dialog, fmt, Heading, IconBox, Panel, useApp } from '../ui';
import {
  Blank,
  duration,
  field,
  KeyField,
  Loading,
  manage,
  Metrics,
  Privacy,
  State,
  Table,
  useReport,
} from './common';

const callStates = {
  preparing: '准备中',
  ready: '已就绪',
  rotating: '轮换中',
  closing: '结束中',
  closed: '已结束',
};
type Call = {
  number: number;
  state: keyof typeof callStates;
  channel: boolean;
  members: number;
  devices: number;
  online: number | null;
  created: number | null;
  revision: number;
  epoch: number;
};
function CallDetails({ row: r }: { row: Call }) {
  const { open, status } = useApp();
  const title = (r.channel ? '频道通话' : '独立通话') + ' #' + r.number;
  function end() {
    const operationId = crypto.randomUUID();
    open(
      <Dialog
        title="结束通话"
        danger
        label="结束通话"
        submit={async (f) => {
          await manage({
            action: 'end',
            number: r.number,
            credential: field(f, 'credential'),
            params: { operationId, revision: r.revision },
          });
          return '通话已结束';
        }}
      >
        <p>将断开{title} 的所有参与者，并停止相关会议。需要此次通话的所有者权限。</p>
        <KeyField label="通话所有者密钥" />
      </Dialog>,
    );
  }
  return (
    <Dialog title={title}>
      <div className="co-info">
        {Object.entries({
          通话状态: callStates[r.state],
          授权成员: r.members,
          已登记设备: r.devices,
          当前连接数: r.state === 'closed' ? 0 : (r.online ?? '无法获取'),
          当前房间已运行: r.created ? duration((Date.now() - r.created) / 1000) : '—',
          房间代次: r.epoch,
          通话版本: 'v' + r.revision,
        }).map(([name, v]) => (
          <div className="line" key={name}>
            {name}
            <b>{v}</b>
          </div>
        ))}
      </div>
      <p>房间运行时间来自 LiveKit，轮换房间后重新计时。已结束的通话不保留在线时长。</p>
      {r.state !== 'closed' && status?.collaboration.media !== 'disabled' && (
        <button type="button" className="danger" onClick={end}>
          结束通话
        </button>
      )}
    </Dialog>
  );
}

export function Calls() {
  const { report, tabs, pager, filter, error } = useReport<Call>('calls');
  const { open, go, status } = useApp();
  if (!report) return <Loading error={error} />;
  const m = report.metrics;
  return (
    <>
      <Heading title="通话管理" hint="查看通话状态、设备登记情况和当前媒体连接。">
        <button onClick={() => go('media')}>
          <RadioTower />
          媒体服务
        </button>
      </Heading>
      <Metrics
        items={[
          ['未结束通话', m.open, PhoneCall],
          ['活跃通话登记设备', m.devices, MonitorSmartphone],
          ['历史通话', m.calls - m.open, History],
        ]}
      />
      {status?.collaboration.media === 'disabled' && (
        <p className="warning">未配置媒体服务，当前只能查看历史记录。</p>
      )}
      <Panel title="通话记录" action={tabs({ '': '全部', open: '未结束', closed: '已结束' })}>
        {report.total ? (
          <Table
            heads={['通话', '状态', '授权成员', '登记设备', '当前连接', '房间时长', '操作']}
            rows={report.items.map((r) => [
              <div className="co-title">
                <IconBox icon={r.channel ? Hash : Phone} tone={r.channel ? 'purple' : 'blue'} />
                <b>
                  {r.channel ? '频道通话' : '独立通话'} #{r.number}
                </b>
              </div>,
              <State tone={r.state === 'closed' ? 'muted' : r.state === 'ready' ? 'green' : 'amber'}>
                {callStates[r.state]}
              </State>,
              r.members,
              r.devices,
              r.state === 'closed' ? '—' : (r.online ?? '未知'),
              r.created ? duration((Date.now() - r.created) / 1000) : '—',
              <button className="textlink" onClick={() => open(<CallDetails row={r} />)}>
                详情
                <ChevronRight />
              </button>,
            ])}
          />
        ) : (
          <Blank icon={Phone} title={filter ? '没有符合条件的通话' : '暂无通话'}>
            从 Ash 发起独立通话或加入频道通话后，可在这里查看连接状态。
          </Blank>
        )}
        {pager}
        <Privacy>登记设备可能已离线，当前连接数由 LiveKit 提供。此页面不显示个人设备标识或通话凭据。</Privacy>
      </Panel>
    </>
  );
}

const meetingStates = {
  ended: '已结束',
  paused: '已暂停',
  waiting: '等待同意',
  recording: '转写中',
  starting: '启动中',
};
type Meeting = {
  number: number;
  started: number;
  ended: number;
  state: keyof typeof meetingStates;
  pending: number;
  segments: number;
  versions: number;
  actions: number;
  claims: number;
};
function Retention({ days }: { days: number }) {
  return (
    <Dialog
      title="会议保留策略"
      label="继续"
      submit={async (f) => {
        const next = Number(field(f, 'days'));
        if (next === days) return '保留策略未变更';
        const save = async () => {
          await manage({ action: 'retention', days: next, previous: days });
          return '已更新会议保留策略';
        };
        if (!next) return save();
        return (
          <Confirm title="确认自动清理" label="启用清理" run={save}>
            超过 {next} 天的已结束会议将被永久删除，包括现有转写、纪要和任务认领。此操作无法撤销，请先备份。
          </Confirm>
        );
      }}
    >
      <label>
        结束后保留天数
        <input name="days" type="number" required min={0} max={3650} defaultValue={days} />
      </label>
      <p>
        填 0 永久保留，最长可设置 3650 天。每分钟检查一次，不清理进行中的会议、已有备份或已发布到笔记的副本。
      </p>
    </Dialog>
  );
}
export function Meetings() {
  const { report, tabs, pager, filter, error } = useReport<Meeting>('meetings');
  const { open, go } = useApp();
  if (!report) return <Loading error={error} />;
  const m = report.metrics;
  const policy = () => open(<Retention days={m.days} />);
  return (
    <>
      <Heading title="会议管理" hint="查看转写进度、纪要版本和跟进任务的认领情况。">
        <button onClick={policy}>
          <Timer />
          保留策略
        </button>
      </Heading>
      <Metrics
        items={[
          ['进行中', m.active, AudioLines],
          ['已生成纪要', m.minutes, FileText],
          ['全部会议', m.meetings, CalendarDays],
        ]}
      />
      <Panel title="会议记录" action={tabs({ '': '全部', active: '进行中', ended: '已结束' })}>
        {report.total ? (
          <Table
            heads={['会议', '转写状态', '会议时长', '转写片段', '纪要版本', '已认领 / 任务']}
            rows={report.items.map((r) => [
              <div className="co-title">
                <IconBox icon={AudioLines} tone="purple" />
                <div>
                  <b>会议 #{r.number}</b>
                  <small>{fmt(r.started)}</small>
                </div>
              </div>,
              <State tone={r.ended ? 'muted' : r.state === 'recording' ? 'green' : 'amber'}>
                {meetingStates[r.state]}
                {r.state === 'waiting' ? ' · ' + r.pending + ' 人' : ''}
              </State>,
              duration(((r.ended || Date.now()) - r.started) / 1000),
              r.segments,
              r.versions ? 'v' + r.versions : '—',
              r.actions ? r.claims + ' / ' + r.actions : '—',
            ])}
          />
        ) : (
          <Blank
            icon={AudioLines}
            title={filter ? '没有符合条件的会议' : '暂无会议记录'}
            action={
              <button className="soft" onClick={() => go('calls')}>
                <Activity />
                查看通话
              </button>
            }
          >
            在 Ash 的频道通话内启动转写。所有与会者确认后，系统才会记录语音。
          </Blank>
        )}
        {pager}
      </Panel>
      <div className="grid2 co-foot">
        <Panel
          title="记录保留"
          action={
            <button className="textlink" onClick={policy}>
              修改策略
            </button>
          }
        >
          <div className="co-title">
            <IconBox icon={Timer} tone="blue" />
            <div>
              <b>{m.days ? '结束后保留 ' + m.days + ' 天' : '永久保留'}</b>
              <small>{m.days ? '每分钟清理到期记录' : '已关闭自动清理'}</small>
            </div>
          </div>
        </Panel>
        <Panel title="会议访问权限">
          <div className="co-title">
            <IconBox icon={Users} tone="green" />
            <p>已确认且仍有频道权限的与会者可在 Ash 中查看转写、纪要和任务。管理台仅显示统计信息。</p>
          </div>
        </Panel>
      </div>
    </>
  );
}
