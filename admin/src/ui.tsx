import {
  isValidElement,
  createContext,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import {
  ArrowLeft,
  ArrowRight,
  Check,
  Copy as CopyGlyph,
  LoaderCircle,
  X,
  Inbox,
  type LucideIcon,
} from 'lucide-react';
import type { Info, Status, Snapshot, Page, Entry } from './types';
import { api } from '../api.js';

export const Context = createContext<{
  info: Info;
  status?: Status;
  data: Snapshot['data'];
  recent: Entry[];
  updated: number;
  open: (modal: ReactNode) => void;
  close: () => void;
  refresh: () => Promise<void>;
  notify: (msg: string) => void;
  go: (page: Page, device?: string) => void;
} | null>(null);
export const useApp = () => useContext(Context)!;
export const message = (e: unknown) => (e instanceof Error ? e.message : '操作失败，请重试。');
export const json = <T = void,>(path: string, value: unknown, method = 'POST') =>
  api<T>(path, method, JSON.stringify(value), { 'Content-Type': 'application/json' });
export const fmt = (time: number) =>
  new Date(time).toLocaleString('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  });
export const expiry = (time: number | null) => (time ? fmt(time) + ' 到期' : '永久有效');
export const size = (n: number) => {
  const unit = Math.min(4, Math.floor(Math.log(Math.max(1, n)) / Math.log(1024)));
  return +(n / 1024 ** unit).toFixed(2) + ' ' + ['B', 'KiB', 'MiB', 'GiB', 'TiB'][unit];
};
export function Logo() {
  return (
    <span className="brand">
      <svg viewBox="0 0 36 36" aria-hidden>
        <path fill="currentColor" d="M1 29 15 4q3-4 6 0l14 25H24L14 12l-2 4 7.5 13H1Z" />
      </svg>
      Ash Cloud
    </span>
  );
}
export function IconBox({ icon: Icon, tone = 'blue' }: { icon: LucideIcon; tone?: string }) {
  return (
    <span className={'iconbox ' + tone}>
      <Icon size={20} />
    </span>
  );
}
export function Copy({
  value,
  label = '复制',
  mini = false,
}: {
  value: string;
  label?: string;
  mini?: boolean;
}) {
  const [done, set] = useState(false);
  async function copy() {
    try {
      await navigator.clipboard.writeText(value);
      set(true);
      setTimeout(() => set(false), 1800);
    } catch {
      window.prompt('请手动复制', value);
    }
  }
  return (
    <button type="button" title={label} aria-label={label} className={mini ? 'icon' : 'soft'} onClick={copy}>
      {done ? <Check /> : <CopyGlyph />}
      {!mini && (done ? '已复制' : label)}
    </button>
  );
}

export function Empty({
  title,
  hint,
  icon: Icon = Inbox,
  children,
}: {
  title: string;
  hint?: string;
  icon?: LucideIcon;
  children?: ReactNode;
}) {
  return (
    <div className="empty">
      <span>
        <Icon />
      </span>
      <strong>{title}</strong>
      {hint && <p>{hint}</p>}
      {children}
    </div>
  );
}
export function Heading({ title, hint, children }: { title: string; hint?: string; children?: ReactNode }) {
  return (
    <div className="heading">
      <div>
        <h1>{title}</h1>
        {hint && <p>{hint}</p>}
      </div>
      {children}
    </div>
  );
}
export function Panel({
  title,
  action,
  children,
  cls = '',
}: {
  title: string;
  action?: ReactNode;
  children: ReactNode;
  cls?: string;
}) {
  return (
    <section className={'panel ' + cls}>
      <div className="panelhead">
        <h2>{title}</h2>
        {action}
      </div>
      {children}
    </section>
  );
}
export function Dialog({
  title,
  children,
  submit,
  label,
  danger = false,
  disable = false,
  onClose,
}: {
  title: string;
  children: ReactNode;
  submit?: (fields: FormData) => Promise<unknown>;
  label?: string;
  danger?: boolean;
  disable?: boolean;
  onClose?: () => void;
}) {
  const { close, notify, refresh, open } = useApp();
  const ref = useRef<HTMLDialogElement>(null);
  const [busy, setBusy] = useState(false),
    [error, setError] = useState('');
  const dismiss = () => {
    if (!busy) (onClose || close)();
  };
  useEffect(() => {
    const d = ref.current!;
    d.showModal();
    return () => d.close();
  }, []);
  return (
    <dialog
      aria-label={title}
      ref={ref}
      onCancel={(e) => {
        e.preventDefault();
        dismiss();
      }}
    >
      <form
        onSubmit={async (e) => {
          e.preventDefault();
          if (!submit || busy) return;
          const fields = new FormData(e.currentTarget);
          setBusy(true);
          setError('');
          try {
            const result = await submit(fields);
            if (!ref.current) return;
            if (isValidElement(result)) open(result);
            else {
              close();
              notify(typeof result === 'string' ? result : '操作成功');
            }
            await refresh();
          } catch (err) {
            setError(message(err));
          } finally {
            setBusy(false);
          }
        }}
      >
        <div className="panelhead">
          <h2>{title}</h2>
          <button aria-label="关闭窗口" className="icon" type="button" disabled={busy} onClick={dismiss}>
            <X />
          </button>
        </div>
        <fieldset disabled={busy}>{children}</fieldset>
        {error && <p role="alert">{error}</p>}
        <footer>
          <button type="button" disabled={busy} onClick={dismiss}>
            {submit ? '取消' : '关闭'}
          </button>
          {submit && (
            <button className={danger ? 'destructive' : 'primary'} disabled={busy || disable}>
              {busy && <LoaderCircle className="spin" />}
              {label || '保存'}
            </button>
          )}
        </footer>
      </form>
    </dialog>
  );
}
export function Confirm({
  title,
  children,
  run,
  label,
  danger = true,
}: {
  title: string;
  children: ReactNode;
  run: () => Promise<unknown>;
  label: string;
  danger?: boolean;
}) {
  return (
    <Dialog title={title} submit={run} label={label} danger={danger}>
      <div className="confirm">{children}</div>
    </Dialog>
  );
}
export function Pager({
  page,
  total,
  onChange,
}: {
  page: number;
  total: number;
  onChange: (n: number) => void;
}) {
  if (total < 2) return null;
  return (
    <div className="pager">
      <button disabled={!page} onClick={() => onChange(page - 1)}>
        <ArrowLeft />
        上一页
      </button>
      第 {page + 1} / {total} 页
      <button disabled={page + 1 >= total} onClick={() => onChange(page + 1)}>
        下一页
        <ArrowRight />
      </button>
    </div>
  );
}
export function Address({ name, value }: { name: string; value: string }) {
  return (
    <div className="address">
      <span>{name}</span>
      <div>
        <code>{value}</code>
        <Copy value={value} mini />
      </div>
    </div>
  );
}
export function Connection() {
  const { info } = useApp();
  return (
    <Dialog title="连接信息">
      <Address name="服务地址" value={info.origin} />
      <Address name="私有分享" value={info.privateOrigin} />
      <Address name="Ash 客户端设置" value={JSON.stringify({ 'ashCloud.serverUrl': info.origin })} />
      <p>
        {info.origin.startsWith('https:')
          ? '仅向可信设备提供配对码。外部浏览器访问 HTTPS 链接需要信任服务器证书。'
          : '当前仅允许本机访问。需要连接其他设备时，请在服务端启用局域网模式。'}
      </p>
    </Dialog>
  );
}
