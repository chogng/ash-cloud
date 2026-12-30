import type { Snapshot } from './src/types';
export function session(onLogout: (reason: string) => void): string;
export function authenticate(value: string): void;
export function remember(enabled?: boolean): void;
export function logout(): void;
export function api<T = void>(
  path: string,
  method?: string,
  body?: BodyInit,
  headers?: Record<string, string>,
  binary?: boolean,
): Promise<T>;
export function pullCatalog(previous?: Snapshot): Promise<Snapshot>;
