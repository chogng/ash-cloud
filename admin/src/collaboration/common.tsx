import { useEffect, useState, type ReactNode } from 'react';
import { LoaderCircle, ShieldCheck, type LucideIcon } from 'lucide-react';
import { api } from '../../api.js';
import { Copy, Dialog, IconBox, Pager, useApp, message, json } from '../ui';

export const manage = <T = void,>(params: unknown) => json<T>('admin/collaboration/manage', params);
export const field = (form: FormData, name: string) => String(form.get(name) || '').trim();
export type Report<T> = { items: T[]; metrics: Record<string, number>; pageSize: number; total: number };
export type Metric = [string, ReactNode, LucideIcon];
export function Metrics({ items }: { items: Metric[] }) {
  return (
    <div className="co-metrics">
      {items.map(([name, count, Icon], i) => (
        <div className="panel" key={name}>
          <IconBox icon={Icon} tone={['blue', 'green', 'purple'][i]} />
          <div>
            <span>{name}</span>
            <b>{count ?? '—'}</b>
          </div>
        </div>
      ))}
    </div>
  );
}
export function KeyField({ label }: { label: string }) {
  return (
    <label>
      {label}
      <input
        type="password"
        required
        autoComplete="off"
        name="credential"
        placeholder="粘贴密钥，仅用于本次管理"
      />
    </label>
  );
}
export function Secret({ title, value, description }: { title: string; value: string; description: string }) {
  const [show, set] = useState(false);
  return (
    <Dialog title={title}>
      <p>{description}</p>
      <div className="co-secret">
        <code>{show ? value : '••••••••••••••••'}</code>
        <button type="button" onClick={() => set(!show)}>
          {show ? '隐藏' : '显示'}
        </button>
        <Copy label="复制" value={value} />
      </div>
      <Privacy>关闭后将无法再次查看。请通过可信渠道传递密钥。</Privacy>
    </Dialog>
  );
}
export function Privacy({ children }: { children: ReactNode }) {
  return (
    <p className="co-note">
      <ShieldCheck />
      {children}
    </p>
  );
}
export function State({ children, tone = 'muted' }: { children: ReactNode; tone?: string }) {
  return <span className={'co-state ' + tone}>{children}</span>;
}
export function Blank({
  icon: Icon,
  title,
  children,
  action,
}: {
  icon: LucideIcon;
  title: string;
  children: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="co-blank">
      <div className="co-symbol">
        <Icon />
      </div>
      <strong>{title}</strong>
      <p>{children}</p>
      {action}
    </div>
  );
}
export function Table({ heads, rows }: { heads: string[]; rows: ReactNode[][] }) {
  return (
    <div className="co-table">
      <table>
        <thead>
          <tr>
            {heads.map((h) => (
              <th key={h}>{h}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((row, i) => (
            <tr key={i}>
              {row.map((v, j) => (
                <td key={heads[j]} data-label={heads[j]}>
                  {v}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
export function useReport<T>(path: string) {
  const { updated } = useApp();
  const [filter, change] = useState(''),
    [page, set] = useState(0);
  const [report, put] = useState<Report<T>>(),
    [error, fail] = useState('');
  useEffect(() => {
    let active = true;
    api<Report<T>>('admin/collaboration/' + path + '?page=' + page + '&filter=' + filter)
      .then((r) => {
        if (!active) return;
        if (page > 0 && r.items.length === 0) {
          set(0);
          return;
        }
        put(r);
        fail('');
      })
      .catch((e) => {
        if (active) {
          fail(message(e));
          put(undefined);
        }
      });
    return () => {
      active = false;
    };
  }, [updated, path, page, filter]);
  const move = (n: number) => {
    put(undefined);
    set(n);
  };
  const tabs = (options: Record<string, string>) => (
    <div className="co-tabs">
      {Object.entries(options).map(([v, title]) => (
        <button
          key={v}
          aria-pressed={v === filter}
          onClick={() => {
            if (filter !== v) {
              move(0);
              change(v);
            }
          }}
        >
          {title}
        </button>
      ))}
    </div>
  );
  const pager = report && (
    <Pager page={page} total={Math.ceil(report.total / report.pageSize)} onChange={move} />
  );
  return { report, filter, tabs, pager, error };
}
export function Loading({ error }: { error?: string }) {
  const { refresh } = useApp();
  return error ? (
    <div role="alert" className="warning">
      {error}
      <button onClick={() => void refresh()}>重新加载</button>
    </div>
  ) : (
    <div className="empty">
      <LoaderCircle className="spin" />
      正在读取服务状态…
    </div>
  );
}
export function duration(seconds: number) {
  const n = Math.max(0, Math.floor(seconds));
  return n < 60
    ? n + ' 秒'
    : n < 3600
      ? Math.floor(n / 60) + ' 分 ' + (n % 60) + ' 秒'
      : Math.floor(n / 3600) + ' 小时 ' + Math.floor((n % 3600) / 60) + ' 分';
}
