import { useEffect, useState, type ReactNode } from 'react';
import {
  Boxes,
  Hash,
  Users,
  KeyRound,
  LogOut,
  Plus,
  UserPlus,
  Pencil,
  Trash2,
  LockKeyhole,
} from 'lucide-react';
import { Address, Confirm, Dialog, Heading, Panel, useApp } from '../ui';
import {
  Blank,
  field,
  KeyField,
  Loading,
  manage,
  Metrics,
  Privacy,
  Secret,
  Table,
  useReport,
} from './common';

type Summary = { number: number; members: number; channels: number; revision: number };
type Role = 'owner' | 'editor' | 'viewer';
type Member = { id: string; name: string; role: Role };
type Channel = { id: string; name: string; parentId?: string; direct?: boolean; memberIds?: string[] };
type Space = {
  id: string;
  name: string;
  memberId: string;
  members: Member[];
  channels: Channel[];
  revision: number;
};
type Session = { credential: string; space: Space };
const roles = { owner: '所有者', editor: '编辑者', viewer: '只读成员' };
function RoleField({ current = 'viewer' }: { current?: Role }) {
  return (
    <label>
      成员权限
      <select name="role" defaultValue={current}>
        {Object.entries(roles).map(([v, label]) => (
          <option key={v} value={v}>
            {label}
          </option>
        ))}
      </select>
    </label>
  );
}
function key() {
  return Array.from(crypto.getRandomValues(new Uint8Array(32)), (b) => b.toString(16).padStart(2, '0')).join(
    '',
  );
}
const workspace = (operation: string, credential: string, params: unknown = {}) =>
  manage<Space>({ action: 'space', operation, credential, params });

export function Channels() {
  const { open, status, updated } = useApp();
  const { report, pager, error } = useReport<Summary>('channels');
  const [session, set] = useState<Session>();
  const [warning, warn] = useState('');
  const credential = session?.credential;
  const origin = status?.collaboration.proxyOrigin || status?.collaboration.origin || '';
  useEffect(() => {
    if (!credential) return;
    let active = true;
    workspace('read', credential)
      .then((space) => {
        if (active)
          set((s) =>
            s?.credential === credential && space.revision >= s.space.revision ? { credential, space } : s,
          );
      })
      .catch(() => {
        if (active) {
          set(undefined);
          warn('无法重新验证空间成员身份，请重新连接。');
        }
      });
    return () => {
      active = false;
    };
  }, [credential, updated]);
  function connect(create = false) {
    const owner = key();
    open(
      <Dialog
        title={create ? '创建协作空间' : '连接已有空间'}
        label={create ? '创建空间' : '连接空间'}
        submit={async (f) => {
          const input = field(f, 'credential');
          const space = create
            ? await workspace('create', input, {
                credential: owner,
                name: field(f, 'name'),
                memberName: field(f, 'memberName'),
              })
            : await workspace('read', input);
          set({ credential: create ? owner : input, space });
          warn('');
          return create ? (
            <Secret
              title="保存所有者登录密钥"
              value={owner}
              description={'使用此密钥和 ' + origin + ' 在 Ash 中登录新空间。'}
            />
          ) : (
            '已连接空间'
          );
        }}
      >
        {create && (
          <>
            <label>
              空间名称
              <input name="name" required maxLength={80} />
            </label>
            <label>
              你的显示名称
              <input name="memberName" required maxLength={80} />
            </label>
          </>
        )}
        <KeyField label={create ? '服务器协作密钥' : '空间成员登录密钥'} />
        {create ? (
          <Address name="在服务器终端获取协作密钥" value="./ash-cloud collaboration-token" />
        ) : (
          <p>使用 Ash 中保存的个人登录密钥。离开此页面后需重新连接。</p>
        )}
      </Dialog>,
    );
  }
  if (!report) return <Loading error={error} />;
  const m = report.metrics;
  return (
    <>
      <Heading title="频道管理" hint="查看本机托管的空间，使用成员身份管理频道和访问权限。">
        {session ? (
          <button onClick={() => set(undefined)}>
            <LogOut />
            断开空间
          </button>
        ) : (
          <div className="co-actions">
            <button onClick={() => connect()}>
              <KeyRound />
              连接空间
            </button>
            <button className="primary" onClick={() => connect(true)}>
              <Plus />
              新建空间
            </button>
          </div>
        )}
      </Heading>
      <Metrics
        items={[
          ['协作空间', m.spaces, Boxes],
          ['频道总数', m.channels, Hash],
          ['成员席位', m.members, Users],
        ]}
      />
      {warning && <p role="alert">{warning}</p>}
      {session ? (
        <Workspace session={session} set={set} origin={origin} />
      ) : (
        <div className="co-split">
          <Panel title="托管空间">
            {report.total ? (
              <>
                <Table
                  heads={['空间编号', '频道', '成员', '修订版本']}
                  rows={report.items.map((row) => [
                    '空间 #' + row.number,
                    row.channels,
                    row.members,
                    'v' + row.revision,
                  ])}
                />
                {pager}
              </>
            ) : (
              <Blank
                icon={Boxes}
                title="还没有协作空间"
                action={
                  <button className="soft" onClick={() => connect(true)}>
                    <Plus />
                    创建第一个空间
                  </button>
                }
              >
                创建空间后，可以建立频道并邀请团队成员。
              </Blank>
            )}
          </Panel>
          <Panel title="连接信息">
            <Address name="协作地址" value={status!.collaboration.origin} />
            {status!.collaboration.proxyOrigin && <Address name="代理地址" value={origin} />}
            <Privacy>连接后仅显示该成员可访问的频道。消息正文不会进入管理台。</Privacy>
          </Panel>
        </div>
      )}
    </>
  );
}

function Workspace({
  session,
  set,
  origin,
}: {
  session: Session;
  set: (s: Session) => void;
  origin: string;
}) {
  const { open } = useApp();
  const { space: s, credential } = session;
  const role = s.members.find((m) => m.id === s.memberId)?.role;
  const editable = role === 'owner' || role === 'editor';
  const rev = { spaceId: s.id, revision: s.revision };
  async function edit(change: object) {
    const space = await workspace('edit', credential, { ...rev, change });
    set({ credential, space });
  }
  function channel(parentId?: string, c?: Channel) {
    open(
      <Dialog
        title={c ? '重命名频道' : parentId ? '添加子频道' : '新建频道'}
        submit={async (f) => {
          const name = field(f, 'name');
          await edit(c ? { type: 'rename', channelId: c.id, name } : { type: 'create', name, parentId });
        }}
      >
        <label>
          频道名称
          <input name="name" required defaultValue={c?.name} maxLength={80} />
        </label>
      </Dialog>,
    );
  }
  function invite() {
    const next = key();
    open(
      <Dialog
        title="邀请成员"
        label="创建邀请"
        submit={async (f) => {
          const space = await workspace('invite', credential, {
            credential: next,
            params: { ...rev, name: field(f, 'name'), role: field(f, 'role') },
          });
          set({ credential, space });
          return (
            <Secret
              title="成员登录密钥"
              value={next}
              description={'请将此密钥和协作地址 ' + origin + ' 发送给受邀成员。'}
            />
          );
        }}
      >
        <label>
          成员名称
          <input name="name" required maxLength={80} />
        </label>
        <RoleField />
      </Dialog>,
    );
  }
  function tree(parent?: string, depth = 0): ReactNode {
    return s.channels
      .filter((c) => (c.parentId ?? undefined) === parent)
      .map((c) => (
        <div key={c.id}>
          <div className="co-entry" style={{ paddingLeft: Math.min(5, depth) * 15 }}>
            {c.memberIds ? <LockKeyhole /> : <Hash />}
            <b>{c.name}</b>
            {editable && !c.direct && (
              <div className="co-actions">
                {!c.memberIds && (
                  <button className="icon" title="添加子频道" onClick={() => channel(c.id)}>
                    <Plus />
                  </button>
                )}
                <button className="icon" title="重命名频道" onClick={() => channel(undefined, c)}>
                  <Pencil />
                </button>
                <button
                  className="icon danger"
                  title="删除频道"
                  onClick={() =>
                    open(
                      <Confirm
                        title="删除频道"
                        label="永久删除"
                        run={() => edit({ type: 'remove', channelId: c.id })}
                      >
                        将永久删除「{c.name}」及其子频道和消息。此操作无法撤销。
                      </Confirm>,
                    )
                  }
                >
                  <Trash2 />
                </button>
              </div>
            )}
          </div>
          {tree(c.id, depth + 1)}
        </div>
      ));
  }
  return (
    <div className="grid2">
      <Panel
        title={s.name}
        action={
          editable && (
            <button className="soft" onClick={() => channel()}>
              <Plus />
              新建频道
            </button>
          )
        }
      >
        {s.channels.length ? (
          tree()
        ) : (
          <Blank icon={Hash} title="暂无可见频道">
            {editable ? '新建频道以组织空间内的讨论。' : '请联系所有者开通访问权限。'}
          </Blank>
        )}
      </Panel>
      <Panel
        title={'成员与权限 · ' + s.members.length}
        action={
          role === 'owner' && (
            <button className="soft" onClick={invite}>
              <UserPlus />
              邀请成员
            </button>
          )
        }
      >
        {s.members.map((m) => (
          <div className="co-entry" key={m.id}>
            <span className="co-avatar">{Array.from(m.name)[0]}</span>
            <b>
              {m.name}
              {m.id === s.memberId ? '（我）' : ''}
            </b>
            <small>{roles[m.role]}</small>
            {role === 'owner' && s.memberId !== m.id && (
              <>
                <button
                  className="icon"
                  title="修改权限"
                  onClick={() =>
                    open(
                      <Dialog
                        title="修改成员权限"
                        submit={(f) => edit({ type: 'setRole', memberId: m.id, role: field(f, 'role') })}
                      >
                        <p>{m.name}</p>
                        <RoleField current={m.role} />
                      </Dialog>,
                    )
                  }
                >
                  <Pencil />
                </button>
                <button
                  className="icon danger"
                  title="移除成员"
                  onClick={() =>
                    open(
                      <Confirm
                        title="移除成员"
                        label="移除"
                        run={() => edit({ type: 'removeMember', memberId: m.id })}
                      >
                        移除后，{m.name} 将失去此空间和关联资源的访问权限。
                      </Confirm>,
                    )
                  }
                >
                  <Trash2 />
                </button>
              </>
            )}
          </div>
        ))}
      </Panel>
    </div>
  );
}
