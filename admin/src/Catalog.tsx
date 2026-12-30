import { useState, type ReactNode } from 'react';
import {
  CloudUpload,
  Download,
  ExternalLink,
  File,
  Globe2,
  History,
  Link2,
  Plus,
  Search,
  Trash2,
  X,
} from 'lucide-react';
import { api } from '../api.js';
import type { Share, StoredFile, Site } from './types';
import {
  Address,
  Confirm,
  Copy,
  Dialog,
  Empty,
  Heading,
  IconBox,
  Pager,
  expiry,
  fmt,
  message,
  size,
  useApp,
} from './ui';

type Section = 'shares' | 'files' | 'sites';
const actions = { shares: '新建分享', files: '上传文件', sites: '发布站点' };
const titles = { shares: '分享管理', files: '文件管理', sites: '站点管理' };
const icons = { shares: Link2, files: File, sites: Globe2 };
const descriptions = {
  shares: '管理公开链接和有效期。私有对话不会出现在此处。',
  files: '文件默认私有。创建链接后，持有链接的人可以下载。',
  sites: '发布静态网站，管理部署历史和当前版本。',
};
const filters = {
  shares: { note: '文本', chat: '对话', pages: '作品' },
  files: { private: '私有', live: '分享中' },
  sites: { off: '已下线', live: '已发布' },
};
export function Catalog({ page }: { page: Section }) {
  const { data, open } = useApp();
  const [query, setQuery] = useState(''),
    [filter, setFilter] = useState('');
  const [index, setIndex] = useState(0);
  const [hover, setHover] = useState(false);
  const create = () => open(page === 'shares' ? <NewShare /> : page === 'sites' ? <Publish /> : <Upload />);
  const type = page === 'shares' ? '分享' : page === 'sites' ? '站点' : '文件';
  const items = [...data[page]].filter((item) => {
    const text = 'title' in item ? item.title : item.name;
    const state =
      'kind' in item
        ? item.kind
        : 'active' in item
          ? item.active
            ? 'live'
            : 'off'
          : item.url
            ? 'live'
            : 'private';
    return (!filter || filter === state) && text.toLowerCase().includes(query.trim().toLowerCase());
  });
  const pages = Math.ceil(items.length / 25);
  const current = Math.max(0, Math.min(index, pages - 1));
  const Icon = icons[page];
  return (
    <div
      className={'catalog' + (hover ? ' dragging' : '')}
      onDragOver={(e) => {
        if (page === 'files') {
          e.preventDefault();
          setHover(true);
        }
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node)) setHover(false);
      }}
      onDrop={(e) => {
        e.preventDefault();
        setHover(false);
        if (page === 'files' && e.dataTransfer.files.length)
          open(<Upload initial={Array.from(e.dataTransfer.files)} />);
      }}
    >
      <Heading title={titles[page]} hint={descriptions[page]}>
        <button className="primary" onClick={create}>
          {page === 'files' ? <CloudUpload /> : <Plus />}
          {actions[page]}
        </button>
      </Heading>
      <section className="panel">
        <div className="toolbar">
          <label className="search">
            <Search />
            <input
              type="search"
              aria-label={'搜索' + type}
              placeholder={'搜索' + type + '…'}
              value={query}
              onChange={(e) => {
                setQuery(e.target.value);
                setIndex(0);
              }}
            />
          </label>
          <select
            aria-label="筛选"
            value={filter}
            onChange={(e) => {
              setFilter(e.target.value);
              setIndex(0);
            }}
          >
            <option value="">全部{page === 'shares' ? '类型' : '状态'}</option>
            {Object.entries(filters[page]).map(([k, v]) => (
              <option value={k} key={k}>
                {v}
              </option>
            ))}
          </select>
          <small>共 {items.length} 项</small>
        </div>
        {page === 'files' && (
          <button className="dropstrip" onClick={create}>
            <CloudUpload />
            拖放文件到此处，或点击选择文件
          </button>
        )}
        {!items.length ? (
          <Empty
            icon={Icon}
            title={filter || query ? '没有匹配项' : '暂无' + type}
            hint={filter || query ? '尝试修改关键词或筛选条件。' : undefined}
          >
            {!filter && !query && page !== 'files' && (
              <button className="soft" onClick={create}>
                {actions[page]}
              </button>
            )}
          </Empty>
        ) : (
          items
            .slice(current * 25, current * 25 + 25)
            .map((item) =>
              'kind' in item ? (
                <ShareRow key={item.id} item={item} />
              ) : 'active' in item ? (
                <SiteRow key={item.name} item={item} />
              ) : (
                <FileRow key={item.id} item={item} />
              ),
            )
        )}
        <Pager
          page={current}
          total={pages}
          onChange={(n) => {
            setIndex(n);
            window.scrollTo(0, 0);
          }}
        />
      </section>
    </div>
  );
}
function Row({
  page,
  title,
  url,
  detail,
  status,
  children,
}: {
  page: Section;
  title: string;
  url: string | null;
  detail: string;
  status: string;
  children: ReactNode;
}) {
  return (
    <div className="row">
      <IconBox icon={icons[page]} tone={page === 'shares' ? 'blue' : page === 'sites' ? 'green' : 'amber'} />
      <div className="meta">
        <strong title={title}>
          {url && page !== 'files' ? (
            <a href={url} target="_blank" rel="noopener noreferrer">
              {title} <ExternalLink />
            </a>
          ) : (
            title
          )}
        </strong>
        <small>{detail}</small>
      </div>
      <span className={url ? 'pill' : 'pill muted'}>{status}</span>
      <div className="controls">
        {url && <Copy label="复制链接" value={url} mini />}
        {children}
      </div>
    </div>
  );
}
function Lifetime() {
  return (
    <label>
      有效期
      <select name="ttl" defaultValue="604800">
        <option value="3600">1 小时</option>
        <option value="86400">1 天</option>
        <option value="604800">7 天</option>
        <option value="2592000">30 天</option>
        <option value="31536000">1 年</option>
        <option value="0">永久</option>
      </select>
    </label>
  );
}
function ResultLink({ title, url }: { title: string; url: string }) {
  return (
    <Dialog title={title}>
      <Address name="访问地址" value={url} />
      <a className="textlink" href={url} target="_blank" rel="noopener noreferrer">
        打开链接 <ExternalLink />
      </a>
    </Dialog>
  );
}
export function NewShare() {
  const { info } = useApp();
  return (
    <Dialog
      title="新建分享"
      label="创建链接"
      submit={async (fields) => {
        const title = String(fields.get('title')).trim(),
          text = String(fields.get('text')).trim();
        if (!title || !text) throw Error('请输入标题和正文。');
        const id = Date.now() + '-' + crypto.randomUUID();
        await api('shares/' + id + '?ttl=' + fields.get('ttl'), 'PUT', JSON.stringify({ title, text }), {
          'Content-Type': 'application/vnd.ash.note+json',
        });
        return <ResultLink title="分享已创建" url={info.origin + '/s/' + id + '/'} />;
      }}
    >
      <label>
        标题
        <input name="title" required maxLength={256} placeholder="分享标题" />
      </label>
      <label>
        正文
        <textarea name="text" required rows={7} placeholder="支持 Markdown" />
      </label>
      <Lifetime />
      <p>所有能连接此服务并持有链接的人都可以查看。</p>
    </Dialog>
  );
}
function ShareRow({ item }: { item: Share }) {
  const { open } = useApp();
  const path = 'shares/' + item.id;
  return (
    <Row
      page="shares"
      title={item.title}
      url={item.url}
      status="分享中"
      detail={filters.shares[item.kind] + ' · ' + expiry(item.expiresAt)}
    >
      <a className="btn" href={item.url} target="_blank" rel="noopener noreferrer">
        预览
      </a>
      <button
        onClick={() =>
          open(
            <Dialog
              title="更改有效期"
              submit={(fields) =>
                api(path + '?ttl=' + fields.get('ttl'), 'PATCH', undefined, { 'If-Match': item.version })
              }
            >
              <p>当前为{expiry(item.expiresAt)}，新时长从保存时起算。</p>
              <Lifetime />
            </Dialog>,
          )
        }
      >
        有效期
      </button>
      <button
        className="danger"
        onClick={() =>
          open(
            <Confirm title="撤销分享" label="撤销" run={() => api(path, 'DELETE')}>
              撤销后将无法通过原链接访问“{item.title}”。
            </Confirm>,
          )
        }
      >
        撤销
      </button>
    </Row>
  );
}
export function Upload({ initial = [] }: { initial?: File[] }) {
  const [files, set] = useState(initial),
    [progress, setProgress] = useState('');
  const { info, refresh } = useApp();
  return (
    <Dialog
      title="上传文件"
      label="开始上传"
      disable={!files.length}
      submit={async () => {
        if (files.some((f) => f.size > info.maxBytes))
          throw Error('请移除超过 ' + size(info.maxBytes) + ' 的文件。');
        for (let i = 0; i < files.length; i++) {
          setProgress('正在上传 ' + (i + 1) + ' / ' + files.length);
          const data = new FormData();
          data.append('file', files[i]);
          try {
            await api('files', 'POST', data);
          } catch (err) {
            set(files.slice(i));
            setProgress('');
            await refresh();
            throw Error('已完成 ' + i + ' 个文件。' + message(err));
          }
        }
        return '已上传 ' + files.length + ' 个文件';
      }}
    >
      <label
        className="dropzone"
        onDragOver={(e) => e.preventDefault()}
        onDrop={(e) => {
          e.preventDefault();
          if (!progress) set([...files, ...Array.from(e.dataTransfer.files)]);
        }}
      >
        <CloudUpload />
        点击选择或拖入文件
        <input
          aria-label="选择文件"
          type="file"
          multiple
          onChange={(e) => {
            set([...files, ...Array.from(e.target.files || [])]);
            e.target.value = '';
          }}
        />
      </label>
      <p>上传后默认私有。单个文件最大 {size(info.maxBytes)}。</p>
      {progress && <p role="status">{progress}</p>}
      <div className="queue">
        {files.map((f, i) => (
          <div className="line" key={i}>
            <strong>{f.name}</strong>
            <small>{size(f.size)}</small>
            <button
              className="icon"
              type="button"
              aria-label="移除文件"
              onClick={() => set(files.filter((_, j) => i !== j))}
            >
              <X />
            </button>
          </div>
        ))}
      </div>
    </Dialog>
  );
}
function FileRow({ item }: { item: StoredFile }) {
  const { open, notify } = useApp();
  const [busy, set] = useState(false);
  const path = 'files/' + item.id;
  async function download() {
    set(true);
    try {
      const data = await api<Blob>(path, 'GET', undefined, {}, true);
      const a = document.createElement('a');
      a.href = URL.createObjectURL(data);
      a.download = item.name;
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 30000);
    } catch (err) {
      notify(message(err));
    } finally {
      set(false);
    }
  }
  return (
    <Row
      page="files"
      title={item.name}
      url={item.url}
      detail={size(item.bytes) + ' · ' + (item.url ? expiry(item.expiresAt) : fmt(item.createdAt))}
      status={item.url ? '分享中' : '私有'}
    >
      <button title="下载" aria-label="下载" disabled={busy} onClick={download}>
        <Download />
      </button>
      {item.url ? (
        <button
          onClick={() =>
            open(
              <Confirm title="撤销下载链接" label="撤销" run={() => api(path + '/link', 'DELETE')}>
                链接将失效，文件仍会保留。
              </Confirm>,
            )
          }
        >
          撤销链接
        </button>
      ) : (
        <button
          onClick={() =>
            open(
              <Dialog
                title="创建下载链接"
                label="创建链接"
                submit={async (f) => {
                  const link = await api<{ url: string }>(path + '/link?ttl=' + f.get('ttl'), 'POST');
                  return <ResultLink title="链接已创建" url={link.url} />;
                }}
              >
                <strong>{item.name}</strong>
                <Lifetime />
              </Dialog>,
            )
          }
        >
          创建链接
        </button>
      )}
      <button
        className="danger"
        title="删除文件"
        aria-label="删除文件"
        onClick={() =>
          open(
            <Confirm title="删除文件" label="删除" run={() => api(path, 'DELETE')}>
              将永久删除“{item.name}”并撤销下载链接。
            </Confirm>,
          )
        }
      >
        <Trash2 />
      </button>
    </Row>
  );
}
export function Publish({ site }: { site?: Site }) {
  const { info, data } = useApp();
  const [folder, setFolder] = useState(false);
  return (
    <Dialog
      title={site ? '更新站点' : '发布站点'}
      label={site ? '发布新版本' : '发布'}
      submit={async (f) => {
        const name = String(f.get('name'));
        if (!/^[a-z0-9][a-z0-9-]{0,62}$/.test(name) || name.endsWith('-'))
          throw Error('请使用小写字母、数字，连字符只能放在中间。');
        if (!site && data.sites.some((s) => s.name === name)) throw Error('该站点已存在，请从列表选择更新。');
        const bundle = new FormData();
        let bytes = 0,
          count = 0;
        for (const file of f.getAll('bundle') as File[]) {
          const path = folder ? file.webkitRelativePath.split('/').slice(1).join('/') : 'index.html';
          if (path.split('/').some((part) => part.startsWith('.') || part === 'node_modules')) continue;
          count++;
          bytes += file.size;
          bundle.append(path, file, file.name);
        }
        if (!bundle.has('index.html')) throw Error('网站目录的根目录需要包含 index.html。');
        if (count > 2048 || bytes > info.maxBytes) throw Error('上传内容超过限制。');
        const result = await api<{ url: string }>('sites/' + name + '?spa=' + f.has('spa'), 'PUT', bundle, {
          'If-Match': String(site?.active || 0),
        });
        return <ResultLink title="站点已发布" url={result.url} />;
      }}
    >
      <label>
        站点名称
        <input
          required
          name="name"
          maxLength={63}
          defaultValue={site?.name}
          readOnly={!!site}
          placeholder="例如 my-project"
        />
      </label>
      <label>
        上传方式
        <select onChange={(e) => setFolder(e.target.value === 'dir')}>
          <option value="file">单个 HTML 文件</option>
          <option value="dir">网站目录</option>
        </select>
      </label>
      <label>
        选择内容
        <input
          key={String(folder)}
          type="file"
          name="bundle"
          required
          multiple={folder}
          accept={folder ? undefined : '.html,.htm'}
          ref={(el) => {
            if (el) el.webkitdirectory = folder;
          }}
        />
      </label>
      <label className="check">
        <input
          type="checkbox"
          name="spa"
          defaultChecked={site?.versions.find((v) => v.version === site.active)?.spa}
        />
        单页应用路由回退
      </label>
      <p>仅上传可公开的静态内容。最多 {size(info.maxBytes)}、2,048 个文件，每次发布替换整套内容。</p>
    </Dialog>
  );
}
function SiteRow({ item }: { item: Site }) {
  const { open } = useApp();
  const path = 'sites/' + item.name;
  const active = item.versions.find((v) => v.version === item.active);
  return (
    <Row
      page="sites"
      title={item.name}
      url={item.active ? item.url : null}
      detail={
        (active ? 'v' + active.version + ' · ' + size(active.bytes) + ' · ' : '') + fmt(item.modifiedAt)
      }
      status={item.active ? '已发布' : '已下线'}
    >
      <button onClick={() => open(<Publish site={item} />)}>更新</button>
      <button
        onClick={() =>
          open(
            <Dialog title={item.name + ' · 历史版本'}>
              {item.versions.map((v) => (
                <div className="version" key={v.version}>
                  <div>
                    <strong>v{v.version}</strong>
                    <small>
                      {fmt(v.createdAt)} · {size(v.bytes)} · {v.files} 个文件
                    </small>
                  </div>
                  {v.version === item.active ? (
                    <span className="pill">当前版本</span>
                  ) : (
                    <div className="controls">
                      <button
                        type="button"
                        onClick={() =>
                          open(
                            <Confirm
                              title="发布历史版本"
                              label="确认发布"
                              danger={false}
                              run={() => api(path + '/rollback/' + v.version, 'POST')}
                            >
                              “{item.name}”将切换至 v{v.version}。
                            </Confirm>,
                          )
                        }
                      >
                        发布此版本
                      </button>
                      <button
                        type="button"
                        className="danger"
                        onClick={() =>
                          open(
                            <Confirm
                              title="删除历史版本"
                              label="删除"
                              run={() => api(path + '/versions/' + v.version, 'DELETE')}
                            >
                              将永久删除“{item.name}”的 v{v.version}。
                            </Confirm>,
                          )
                        }
                      >
                        删除
                      </button>
                    </div>
                  )}
                </div>
              ))}
            </Dialog>,
          )
        }
      >
        <History />
        历史版本
      </button>
      {item.active ? (
        <button
          className="danger"
          onClick={() =>
            open(
              <Confirm title="下线站点" label="下线" run={() => api(path + '/unpublish', 'POST')}>
                停止对外提供“{item.name}”。保留的版本仍可重新发布。
              </Confirm>,
            )
          }
        >
          下线
        </button>
      ) : (
        <button
          className="danger"
          onClick={() =>
            open(
              <Confirm title="删除站点" label="删除" run={() => api(path, 'DELETE')}>
                将永久删除“{item.name}”的全部版本。
              </Confirm>,
            )
          }
        >
          删除
        </button>
      )}
    </Row>
  );
}
