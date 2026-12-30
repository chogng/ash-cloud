import {
  ArrowUpRight,
  ChevronRight,
  CloudUpload,
  Database,
  Folder,
  Globe2,
  HardDrive,
  Link2,
  MonitorSmartphone,
  Plus,
  QrCode,
  Server,
} from 'lucide-react';
import { Landscape } from './Landscape';
import { Activity, Pair } from './Devices';
import { NewShare, Publish, Upload } from './Catalog';
import { Connection, Copy, Heading, IconBox, Panel, size, useApp } from './ui';
import type { Page } from './types';

export function Storage() {
  const { status, go } = useApp();
  if (!status) return null;
  const { usage: u, policy } = status;
  const limit = policy.limitMiB * 1024 ** 2;
  const share = (u.storedShareBytes / limit) * 100;
  const used = (u.storedBytes / limit) * 100;
  return (
    <Panel
      cls="storage"
      title="存储空间"
      action={
        <button className="icon" title="存储策略" aria-label="存储策略" onClick={() => go('settings')}>
          <ChevronRight />
        </button>
      }
    >
      <div className="usage">
        <div className="meter">
          <svg viewBox="0 0 110 110" role="img" aria-label={'已使用 ' + size(u.storedBytes)}>
            <circle cx="55" cy="55" r="47" stroke="var(--track)" />
            <circle
              cx="55"
              cy="55"
              r="47"
              stroke="var(--blue)"
              pathLength="100"
              strokeDasharray={Math.min(100, used) + ' 100'}
            />
            <circle
              cx="55"
              cy="55"
              r="47"
              stroke="var(--teal)"
              pathLength="100"
              strokeDasharray={Math.min(100, share) + ' 100'}
            />
          </svg>
          <div>
            <b>
              {used < 1 && used > 0 ? '<1' : Math.round(used)}
              <small>%</small>
            </b>
            <span>已使用</span>
          </div>
        </div>
        <div className="legend">
          <div>
            <i />
            文件与站点<b>{size(u.blobBytes)}</b>
          </div>
          <div>
            <i />
            分享正文<b>{size(u.storedShareBytes)}</b>
          </div>
          <div>
            <i />
            剩余配额<b>{size(Math.max(0, limit - u.storedBytes))}</b>
          </div>
        </div>
      </div>
      <div className="capacity">
        <HardDrive />
        {size(u.storedBytes)} / {size(limit)}
        <span>去重后</span>
      </div>
    </Panel>
  );
}
export function Overview() {
  const { data, info, status, recent, go, open, updated } = useApp();
  const cards = [
    ['shares', '公开分享', data.shares.length, Link2, 'blue'],
    ['files', '文件总数', data.files.length, Folder, 'amber'],
    ['sites', '托管站点', data.sites.length, Globe2, 'green'],
    ['devices', '配对设备', status?.usage.devices, MonitorSmartphone, 'purple'],
  ] as const;
  const quick = [
    ['新建分享', Plus, 'blue', <NewShare />],
    ['上传文件', CloudUpload, 'amber', <Upload />],
    ['发布站点', Globe2, 'green', <Publish />],
    ['配对设备', QrCode, 'purple', <Pair />],
  ] as const;
  const jump = (title: string, page: Page) => (
    <button className="textlink" onClick={() => go(page)}>
      {title}
      <ChevronRight />
    </button>
  );
  const address = new URL(info.origin);
  return (
    <>
      <Heading title="概览">
        <small>上次同步 {new Date(updated).toLocaleTimeString('zh-CN', { hour12: false })}</small>
      </Heading>
      <div className={'overview' + (!status ? ' remote' : '')}>
        <section className="hero">
          <Landscape banner />
          <div className="hero-text">
            <span className="kicker">
              <Server />
              {address.protocol === 'https:' ? '局域网服务器' : '本机服务器'}
            </span>
            <h2>Ash Cloud</h2>
            <div className="host">
              <code>{info.origin}</code>
              <Copy value={info.origin} label="复制服务地址" mini />
            </div>
            <button className="primary" onClick={() => open(<Connection />)}>
              连接信息
              <ArrowUpRight />
            </button>
          </div>
        </section>
        <Storage />
        <div className="stats">
          {cards.map(
            ([page, label, n, icon, tone]) =>
              n != null && (
                <button className="stat panel" key={page} onClick={() => go(page)}>
                  <IconBox icon={icon} tone={tone} />
                  <div>
                    <span>{label}</span>
                    <b>{n.toLocaleString()}</b>
                  </div>
                  <ArrowUpRight />
                </button>
              ),
          )}
        </div>
        {status && (
          <Panel title="最近操作" cls="recent" action={jump('查看全部', 'audit')}>
            <Activity items={recent} compact />
          </Panel>
        )}
        <Panel title="快捷操作" cls="quickpanel">
          <div className="quick">
            {quick.map(
              ([label, Icon, tone, component]) =>
                (status || label !== '配对设备') && (
                  <button key={label} onClick={() => open(component)}>
                    <IconBox icon={Icon} tone={tone} />
                    {label}
                    <ChevronRight />
                  </button>
                ),
            )}
          </div>
          {status && (
            <button className="dbjump" onClick={() => go('database')}>
              <Database />
              数据库 v{status.schemaVersion}
              <ChevronRight />
            </button>
          )}
        </Panel>
      </div>
    </>
  );
}
