export type ServicePage = 'channels' | 'documents' | 'calls' | 'meetings' | 'media';
export type Page =
  | ServicePage
  | 'overview'
  | 'shares'
  | 'files'
  | 'sites'
  | 'devices'
  | 'database'
  | 'audit'
  | 'settings';
export type Info = { origin: string; privateOrigin: string; maxBytes: number; localAdmin: boolean };
export type Share = {
  id: string;
  title: string;
  url: string;
  sharedAt: number;
  expiresAt: number | null;
  kind: 'chat' | 'pages' | 'note';
  version: string;
};
export type StoredFile = {
  id: string;
  name: string;
  url: string | null;
  createdAt: number;
  expiresAt: number | null;
  bytes: number;
  sha256: string;
};
export type Release = { version: number; files: number; bytes: number; createdAt: number; spa: boolean };
export type Site = {
  name: string;
  active: number | null;
  modifiedAt: number;
  versions: Release[];
  url: string;
};
export type Device = {
  id: string;
  label: string;
  createdAt: number;
  lastSeenAt: number | null;
  account?: string;
  deviceName?: string;
  execution?: { controller: string; os: string; busy: boolean } | null;
};
export type Snapshot = { cursor: string; data: { shares: Share[]; files: StoredFile[]; sites: Site[] } };
export type Policy = { limitMiB: number; reserveMiB: number; keepVersions: number; maxAgeDays: number };
export type Status = {
  collaboration: {
    origin: string;
    proxyOrigin: string | null;
    media: 'disabled' | 'external' | 'onDemand' | 'always';
    mediaRunning: boolean | null;
  };
  schemaVersion: number;
  migrations: { version: number; name: string; appliedAt: number }[];
  policy: Policy;
  usage: {
    storedBytes: number;
    availableBytes: number;
    logicalShareBytes: number;
    storedShareBytes: number;
    shareLimitBytes: number;
    blobBytes: number;
    devices: number;
  };
};
export type Entry = {
  id: number;
  createdAt: number;
  actor: string;
  deviceId: string | null;
  action: string;
  target: string | null;
  version: number | null;
};
export type AuditPage = { items: Entry[]; nextBefore: number | null };
export type Maintenance = {
  directory: string;
  backups: { id: string; createdAt: number | null; bytes: number | null }[];
  job: null | {
    action: 'check' | 'backup' | 'verify' | 'restore';
    startedAt: number;
    finishedAt?: number;
    state: 'running' | 'done' | 'failed';
    result?: { id?: string; path?: string; version?: number; blobs?: number; bodies?: number };
  };
};
