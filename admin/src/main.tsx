import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import {
  ArrowRight,
  CheckCircle2,
  ChevronRight,
  Database,
  Eye,
  EyeOff,
  Folder,
  Globe2,
  History,
  KeyRound,
  LayoutGrid,
  Link2,
  LoaderCircle,
  LogOut,
  Menu,
  MonitorSmartphone,
  Moon,
  PanelLeft,
  RefreshCw,
  Settings2,
  Sun,
  X,
} from 'lucide-react';
import { api, authenticate, logout, pullCatalog, remember, session } from '../api.js';
import { Context, Logo, Copy, message } from './ui';
import { Landscape } from './Landscape';
import { Overview } from './Overview';
import { Collaboration, servicePages, isService } from './collaboration';
import { Catalog } from './Catalog';
import { Audit, Devices } from './Devices';
import { DatabasePage, Settings } from './System';
import type { AuditPage, Info, Page, Snapshot, Status, Entry } from './types';

const pages = {
  overview: ['概览', LayoutGrid],
  shares: ['分享管理', Link2],
  files: ['文件管理', Folder],
  sites: ['站点管理', Globe2],
  ...servicePages,
  devices: ['设备管理', MonitorSmartphone],
  database: ['数据库', Database],
  audit: ['操作审计', History],
  settings: ['系统设置', Settings2],
} as const;
const all = Object.keys(pages) as Page[];
const local: Page[] = [...all.filter(isService), 'devices', 'database', 'audit'];
const idleMinutes = () => Number(localStorage.getItem('ash-idle') ?? 30);
function expired() {
  const last = Number(sessionStorage.getItem('ash-last'));
  return last > 0 && idleMinutes() > 0 && Date.now() - last >= idleMinutes() * 60000;
}

function App() {
  const media = window.matchMedia('(prefers-color-scheme: dark)');
  const [dark, setDark] = useState(
    localStorage.getItem('ash-theme') ? localStorage.getItem('ash-theme') === 'dark' : media.matches,
  );
  const [account, setAccount] = useState<Info>();
  const [loading, setLoading] = useState(false),
    [error, setError] = useState('');
  const [show, setShow] = useState(false);
  const [keep, setKeep] = useState(true);
  const generation = useRef(0);
  useEffect(() => {
    document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  }, [dark]);
  const toggle = (
    <button
      type="button"
      className="icon theme"
      aria-label={dark ? '切换浅色' : '切换深色'}
      title={dark ? '切换浅色' : '切换深色'}
      onClick={() => {
        localStorage.setItem('ash-theme', dark ? 'light' : 'dark');
        setDark(!dark);
      }}
    >
      {dark ? <Sun /> : <Moon />}
    </button>
  );
  async function connect(token: string) {
    if (!token.trim()) return;
    const id = ++generation.current;
    setError('');
    setLoading(true);
    authenticate(token.trim());
    try {
      const info = await api<Info>('info');
      if (generation.current !== id) return;
      remember(keep);
      sessionStorage.setItem('ash-last', String(Date.now()));
      setAccount(info);
    } catch (e) {
      if (id === generation.current) setError(message(e));
    } finally {
      if (id === generation.current) setLoading(false);
    }
  }
  useEffect(() => {
    const cached = session((reason) => {
      ++generation.current;
      setAccount(undefined);
      setLoading(false);
      setShow(false);
      setError(reason);
      sessionStorage.removeItem('ash-last');
      history.replaceState(null, '', location.pathname);
    });
    if (cached) {
      if (expired()) logout();
      else void connect(cached);
    }
  }, []);
  if (account) return <Shell info={account} toggle={toggle} />;
  return (
    <main className="login">
      <Landscape />
      <div className="loginbar">
        <Logo />
        {toggle}
      </div>
      <form
        className="loginbox"
        onSubmit={(e) => {
          e.preventDefault();
          void connect(String(new FormData(e.currentTarget).get('key')));
        }}
      >
        <div className="loginmark">
          <Logo />
        </div>
        <h1>登录控制台</h1>
        <p>使用 Ash Cloud 管理密钥连接此服务器</p>
        <label htmlFor="key">管理密钥</label>
        <div className="key">
          <KeyRound />
          <input
            name="key"
            id="key"
            type={show ? 'text' : 'password'}
            placeholder="粘贴管理密钥"
            autoComplete="current-password"
            required
            autoFocus
          />
          <button
            type="button"
            aria-label={show ? '隐藏密钥' : '显示密钥'}
            className="icon"
            onClick={() => setShow(!show)}
          >
            {show ? <EyeOff /> : <Eye />}
          </button>
        </div>
        <label className="check">
          <input type="checkbox" checked={keep} onChange={(e) => setKeep(e.target.checked)} />
          在此标签页保持登录
        </label>
        {error && <p role="alert">{error}</p>}
        <button disabled={loading} className="primary">
          {loading ? (
            <>
              <LoaderCircle className="spin" />
              连接中
            </>
          ) : (
            <>
              登录控制台
              <ArrowRight />
            </>
          )}
        </button>
        <div className="help">
          <p>在服务器终端运行以下命令获取密钥</p>
          <div className="command">
            <code>./ash-cloud token</code>
            <Copy mini label="复制命令" value="./ash-cloud token" />
          </div>
        </div>
      </form>
    </main>
  );
}

function route(info: Info) {
  const [key, device] = location.hash.slice(1).split('/');
  const page = all.find((p) => p === key && (info.localAdmin || !local.includes(p))) || 'overview';
  return { page, device: page === 'audit' && /^[a-f0-9]{32}$/.test(device) ? device : '' };
}

function Shell({ info, toggle }: { info: Info; toggle: ReactNode }) {
  const [{ page, device }, setRoute] = useState(() => route(info));
  const [menu, setMenu] = useState(false),
    [collapsed, setCollapsed] = useState(false);
  const [modal, setModal] = useState<ReactNode>(null),
    [toast, setToast] = useState('');
  const [model, setModel] = useState<{
    snapshot: Snapshot;
    status?: Status;
    recent: Entry[];
    updated: number;
  }>();
  const [problem, setProblem] = useState(''),
    [busy, setBusy] = useState(false);
  const snapshot = useRef<Snapshot | undefined>(undefined),
    run = useRef(0);
  const refresh = useCallback(async () => {
    const id = ++run.current;
    setBusy(true);
    try {
      const [next, status, audit] = await Promise.all([
        pullCatalog(snapshot.current),
        info.localAdmin ? api<Status>('admin/status') : undefined,
        info.localAdmin ? api<AuditPage>('admin/audit?limit=5') : undefined,
      ]);
      if (id !== run.current) return;
      snapshot.current = next;
      setModel({ snapshot: next, status, recent: audit?.items || [], updated: Date.now() });
      setProblem('');
    } catch (e) {
      if (run.current === id) setProblem(message(e));
    } finally {
      if (run.current === id) setBusy(false);
    }
  }, [info]);
  useEffect(() => {
    void refresh();
    return () => {
      ++run.current;
    };
  }, [refresh]);
  useEffect(() => {
    const nav = () => {
      setRoute(route(info));
      setMenu(false);
      setModal(null);
      window.scrollTo(0, 0);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setMenu(false);
    };
    window.addEventListener('hashchange', nav);
    window.addEventListener('keydown', key);
    return () => {
      window.removeEventListener('hashchange', nav);
      window.removeEventListener('keydown', key);
    };
  }, [info]);
  useEffect(() => {
    if (busy || modal || page === 'settings') return;
    const sync = () => {
      if (!document.hidden && !expired()) void refresh();
    };
    const timer = setInterval(sync, 30000);
    document.addEventListener('visibilitychange', sync);
    return () => {
      clearInterval(timer);
      document.removeEventListener('visibilitychange', sync);
    };
  }, [busy, modal, page, refresh]);
  useEffect(() => {
    const check = () => {
      if (expired()) logout();
    };
    const touch = () => {
      if (expired()) logout();
      else sessionStorage.setItem('ash-last', String(Date.now()));
    };
    const interval = window.setInterval(check, 5000);
    const events = ['pointerdown', 'keydown', 'wheel', 'touchstart'];
    events.forEach((k) => window.addEventListener(k, touch, { passive: true, capture: true }));
    document.addEventListener('visibilitychange', check);
    return () => {
      window.clearInterval(interval);
      events.forEach((k) => window.removeEventListener(k, touch, true));
      document.removeEventListener('visibilitychange', check);
    };
  }, []);
  useEffect(() => {
    if (!toast) return;
    const timer = setTimeout(() => setToast(''), 3200);
    return () => clearTimeout(timer);
  }, [toast]);
  useEffect(() => {
    document.title = pages[page][0] + ' · Ash Cloud';
  }, [page]);
  function go(target: Page, id = '') {
    setMenu(false);
    location.hash = target + (id ? '/' + id : '');
  }
  const nav = (items: Page[]) =>
    items
      .filter((p) => info.localAdmin || !local.includes(p))
      .map((p) => {
        const [label, Icon] = pages[p];
        return (
          <a
            key={p}
            title={label}
            href={'#' + p}
            onClick={() => setMenu(false)}
            aria-current={page === p ? 'page' : undefined}
          >
            <Icon />
            <span>{label}</span>
          </a>
        );
      });
  return (
    <div className={'shell' + (menu ? ' menu' : '') + (collapsed ? ' compact' : '')}>
      {menu && <button className="scrim" aria-label="关闭菜单" onClick={() => setMenu(false)} />}
      <aside>
        <a className="wordmark" href="#overview" onClick={() => setMenu(false)}>
          <Logo />
        </a>
        <nav>
          <small>工作空间</small>
          {nav(all.slice(0, 4))}
          {info.localAdmin && (
            <>
              <small>协作服务</small>
              {nav(all.filter(isService))}
            </>
          )}
          <small>系统</small>
          {nav(['devices', 'database', 'audit', 'settings'])}
        </nav>
        <div className="account">
          <div className="avatar">{info.localAdmin ? 'A' : 'D'}</div>
          <div>
            <strong>{info.localAdmin ? '本机管理员' : '内容管理员'}</strong>
            <small>{new URL(info.origin).hostname}</small>
          </div>
          <button title="退出登录" aria-label="退出登录" className="icon" onClick={logout}>
            <LogOut />
          </button>
        </div>
      </aside>
      <div className="workspace">
        <header>
          <button
            className="icon desktop"
            title="切换侧边栏"
            aria-label="切换侧边栏"
            onClick={() => setCollapsed(!collapsed)}
          >
            <PanelLeft />
          </button>
          <button aria-label="打开菜单" className="icon mobile" onClick={() => setMenu(true)}>
            <Menu />
          </button>
          <span className="crumb">
            控制台
            <ChevronRight />
          </span>
          <b>{pages[page][0]}</b>
          <span className={'online' + (problem ? ' offline' : '')}>
            <i />
            {problem ? '同步异常' : model ? '服务在线' : '连接中'}
          </span>
          <button
            className="icon"
            aria-label="刷新"
            title="刷新"
            disabled={busy}
            onClick={() => void refresh()}
          >
            <RefreshCw className={busy ? 'spin' : ''} />
          </button>
          {toggle}
          <button className="icon mobile" title="退出登录" aria-label="退出登录" onClick={logout}>
            <LogOut />
          </button>
        </header>
        <main className="content">
          {problem && (
            <div className="warning" role="alert">
              {problem}
              <button onClick={() => void refresh()}>重试</button>
            </div>
          )}
          {!model && !problem && (
            <div className="empty">
              <LoaderCircle className="spin" />
              正在同步目录…
            </div>
          )}
          {model && (
            <Context.Provider
              value={{
                info,
                status: model.status,
                updated: model.updated,
                data: model.snapshot.data,
                recent: model.recent,
                open: setModal,
                close: () => setModal(null),
                notify: setToast,
                go,
                refresh,
              }}
            >
              {page === 'overview' ? (
                <Overview />
              ) : isService(page) ? (
                <Collaboration key={page} section={page} />
              ) : page === 'devices' ? (
                <Devices />
              ) : page === 'audit' ? (
                <Audit key={device} device={device} />
              ) : page === 'database' ? (
                <DatabasePage />
              ) : page === 'settings' ? (
                <Settings />
              ) : (
                <Catalog key={page} page={page} />
              )}
              {modal}
            </Context.Provider>
          )}
        </main>
      </div>
      {toast && (
        <div className="toast" role="status">
          <CheckCircle2 />
          {toast}
          <button className="icon" onClick={() => setToast('')} aria-label="关闭提示">
            <X />
          </button>
        </div>
      )}
    </div>
  );
}
createRoot(document.getElementById('app')!).render(<App />);
