import { useEffect, useState } from 'react';
import { FilePenLine, Users, BookOpen, UserPlus, RefreshCcw, UserMinus, Globe2, Plus } from 'lucide-react';
import { Confirm, Copy, Dialog, Heading, Panel, useApp } from '../ui';
import {
  Blank,
  field,
  KeyField,
  Loading,
  manage,
  Metrics,
  Privacy,
  Secret,
  State,
  Table,
  useReport,
  type Report,
} from './common';

type Room = {
  id: string;
  notes: boolean;
  online: number;
  members: number;
  version: number;
  checkpoint: number;
};
type DocumentReport = Report<Room> & { origins: string[]; environment: string[] };
type Member = { principalId: string; displayName: string; role: 'owner' | 'viewer' | 'editor' };
type Session = { roomId: string; credential: string; members: Member[] };
function request<T>(id: string, credential: string, operation: string, params: object = {}) {
  return manage<T>({ action: 'room', credential, operation, params: { roomId: id, ...params } });
}
function Origins({ origins, environment }: DocumentReport) {
  const { open } = useApp();
  const values = [...new Set([...origins, ...environment])];
  function configure() {
    open(
      <Dialog
        title="浏览器编辑器来源"
        submit={async (f) => {
          const next = Array.from(new Set(field(f, 'origins').split(/\s+/).filter(Boolean)));
          for (const s of next) {
            let url;
            try {
              url = new URL(s);
            } catch {
              throw new Error('请输入完整的来源地址。');
            }
            if (!['http:', 'https:'].includes(url.protocol) || url.origin !== s)
              throw new Error('来源仅包含协议、主机与可选端口，不包含路径或末尾斜杠。');
          }
          await manage({ action: 'origins', origins: next, previous: origins });
          return '已更新浏览器来源';
        }}
      >
        <label>
          可信来源，每行一个
          <textarea
            rows={5}
            name="origins"
            defaultValue={origins.join('\n')}
            placeholder="https://editor.example"
          />
        </label>
        <p>保存后立即生效。仅添加你信任的编辑器，留空会关闭文件中设置的来源。</p>
        {environment.length > 0 && <p>环境变量还允许 {environment.join('、')}，此处无法修改。</p>}
      </Dialog>,
    );
  }
  return (
    <Panel
      title="浏览器编辑器"
      action={
        <button className="soft" onClick={configure}>
          <Plus />
          管理来源
        </button>
      }
    >
      {values.length ? (
        values.map((v) => (
          <div className="co-entry" key={v}>
            <Globe2 />
            <b>{v}</b>
            <small>{environment.includes(v) ? '环境变量' : '配置文件'}</small>
          </div>
        ))
      ) : (
        <>
          <State tone="amber">未配置可信来源</State>
          <p className="co-description">
            带有 Origin 的编辑器请求会被拒绝。添加实际编辑器来源后，浏览器才能连接共享文档和频道笔记。
          </p>
        </>
      )}
      <Privacy>添加来源不会授予文档访问权限，成员仍需提供有效凭据。</Privacy>
    </Panel>
  );
}
export function Documents() {
  const { open, updated } = useApp();
  const { report, tabs, pager, error, filter } = useReport<Room>('documents');
  const [session, set] = useState<Session>();
  const [warning, warn] = useState('');
  const id = session?.roomId,
    credential = session?.credential;
  useEffect(() => {
    if (!id || !credential) return;
    let active = true;
    request<{ members: Member[] }>(id, credential, 'members')
      .then((result) => {
        if (active) set({ roomId: id, credential, members: result.members });
      })
      .catch(() => {
        if (active) {
          set(undefined);
          warn('验证失败，请重新连接房间。');
        }
      });
    return () => {
      active = false;
    };
  }, [updated, id, credential]);
  if (!report) return <Loading error={error} />;
  const m = report.metrics;
  function members(roomId: string) {
    open(
      <Dialog
        title="验证房间所有者"
        label="查看成员"
        submit={async (f) => {
          const key = field(f, 'credential');
          const result = await request<{ members: Member[] }>(roomId, key, 'members');
          set({ roomId, credential: key, members: result.members });
          warn('');
          return '已验证所有者身份';
        }}
      >
        <KeyField label="房间所有者密钥或协作密钥" />
        <p>仅所有者可以邀请、移除成员或重置密钥。频道笔记继承频道权限。</p>
      </Dialog>,
    );
  }
  return (
    <>
      <Heading title="文档协作" hint="检查房间版本、活跃客户端和编辑器访问设置。" />
      <Metrics
        items={[
          ['文档房间', m.rooms, FilePenLine],
          ['频道笔记', m.notes, BookOpen],
          ['在线客户端', m.online, Users],
        ]}
      />
      {warning && <p role="alert">{warning}</p>}
      {session ? (
        <RoomMembers session={session} disconnect={() => set(undefined)} />
      ) : (
        <div className="co-split">
          <Panel title="协作房间" action={tabs({ '': '全部', standalone: '独立文档', notes: '频道笔记' })}>
            {report.items.length ? (
              <Table
                heads={['房间', '版本 / 检查点', '在线', '权限']}
                rows={report.items.map((r) => [
                  <div className="co-id" title={r.id}>
                    <b>{r.notes ? '频道笔记' : '独立文档'}</b>
                    <span>
                      {r.id.slice(-10)}
                      <Copy mini value={r.id} label="复制房间 ID" />
                    </span>
                  </div>,
                  'v' + r.version + ' / v' + r.checkpoint,
                  r.online,
                  r.notes ? '继承频道' : <button onClick={() => members(r.id)}>成员 · {r.members}</button>,
                ])}
              />
            ) : (
              <Blank icon={FilePenLine} title={filter ? '没有符合条件的房间' : '暂无协作文档'}>
                在 Ash 中共享文档或打开频道笔记后，房间会出现在这里。
              </Blank>
            )}
            {pager}
            <Privacy>在线统计采用最近 60 秒的客户端状态，不读取文档正文。</Privacy>
          </Panel>
          <Origins {...(report as DocumentReport)} />
        </div>
      )}
    </>
  );
}

function RoomMembers({ session: s, disconnect }: { session: Session; disconnect: () => void }) {
  const { open } = useApp();
  const act = (op: string, params: object) =>
    request<{ accessToken: string }>(s.roomId, s.credential, op, params);
  const reveal = (token: string) => (
    <Secret title="房间访问密钥" value={token} description={'此密钥仅适用于房间 ' + s.roomId + '。'} />
  );
  return (
    <Panel
      title="房间成员"
      action={
        <div className="co-actions">
          <button
            className="soft"
            onClick={() =>
              open(
                <Dialog
                  title="邀请文档成员"
                  label="创建邀请"
                  submit={async (f) =>
                    reveal(
                      (await act('invites', { displayName: field(f, 'name'), role: field(f, 'role') }))
                        .accessToken,
                    )
                  }
                >
                  <label>
                    显示名称
                    <input name="name" required />
                  </label>
                  <label>
                    文档权限
                    <select name="role">
                      <option value="viewer">只读</option>
                      <option value="editor">编辑</option>
                    </select>
                  </label>
                </Dialog>,
              )
            }
          >
            <UserPlus />
            邀请
          </button>
          <button onClick={disconnect}>返回房间列表</button>
        </div>
      }
    >
      <p>{s.roomId}</p>
      {s.members.map((m) => (
        <div className="co-entry" key={m.principalId}>
          <b>{m.displayName}</b>
          <small>{{ owner: '所有者', editor: '编辑者', viewer: '只读成员' }[m.role]}</small>
          {m.role !== 'owner' && (
            <>
              <button
                className="icon"
                title="重置密钥"
                onClick={() =>
                  open(
                    <Confirm
                      title="重置访问密钥"
                      label="重置"
                      run={async () =>
                        reveal(
                          (await act('members/rotate-token', { principalId: m.principalId })).accessToken,
                        )
                      }
                    >
                      重置后，{m.displayName} 的原密钥将立即失效。
                    </Confirm>,
                  )
                }
              >
                <RefreshCcw />
              </button>
              <button
                className="icon danger"
                title="撤销访问"
                onClick={() =>
                  open(
                    <Confirm
                      title="撤销访问"
                      label="撤销"
                      run={() => act('members/revoke', { principalId: m.principalId })}
                    >
                      撤销 {m.displayName} 的文档访问权限？
                    </Confirm>,
                  )
                }
              >
                <UserMinus />
              </button>
            </>
          )}
        </div>
      ))}
    </Panel>
  );
}
