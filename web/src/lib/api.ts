import { browser } from '$app/environment';
import { goto } from '$app/navigation';

const base = import.meta.env.DEV
  ? import.meta.env.VITE_API_BASE || 'http://localhost:8080'
  : '';

const TOKEN_KEY = 'sp_token';

export function getToken(): string | null {
  if (!browser) return null;
  return localStorage.getItem(TOKEN_KEY);
}

export function setToken(token: string) {
  if (browser) localStorage.setItem(TOKEN_KEY, token);
}

export function clearToken() {
  if (browser) localStorage.removeItem(TOKEN_KEY);
}

export function mediaUrl(id: string): string {
  return `${base}/api/contents/${id}/media?token=${encodeURIComponent(getToken() ?? '')}`;
}

async function request<T = any>(path: string, options: RequestInit = {}): Promise<T> {
  const headers = new Headers(options.headers || {});
  const token = getToken();
  if (token) headers.set('Authorization', `Bearer ${token}`);
  if (options.body && !(options.body instanceof FormData) && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }

  const response = await fetch(base + path, { ...options, headers });

  if (response.status === 401) {
    clearToken();
    if (browser && !location.pathname.startsWith('/login')) {
      goto('/login');
    }
    throw new Error('Требуется вход');
  }

  if (response.status === 204) return null as T;

  const text = await response.text();
  let data: any = null;
  if (text) {
    try {
      data = JSON.parse(text);
    } catch {
      data = text;
    }
  }

  if (!response.ok) {
    const message =
      typeof data === 'string'
        ? data
        : data?.error?.message || data?.error || data?.message || `Ошибка HTTP ${response.status}`;
    throw new Error(message);
  }
  return data as T;
}

export type Status =
  | 'available'
  | 'reserved'
  | 'used'
  | 'dead'
  | 'online'
  | 'offline'
  | 'disabled'
  | 'in_progress'
  | 'completed'
  | 'failed'
  | 'expired'
  | 'cancelled';

export type LinkKind = 'post' | 'comment';
export type WorkMode = 'posts' | 'comments' | 'both';

export interface LinkItem {
  _id: string;
  url: string;
  group: string;
  kind: LinkKind;
  status: Status;
  created_at: string;
}

export interface LinkGroup {
  name: string;
  active: boolean;
  total: number;
  available: number;
  reserved: number;
  used: number;
  dead: number;
  post_total: number;
  post_available: number;
  comment_total: number;
  comment_available: number;
  created_at?: string | null;
}

export interface ContentItem {
  _id: string;
  kind: string;
  text?: string | null;
  filename?: string | null;
  mime?: string | null;
  status: Status;
  created_at: string;
}

export interface MachineItem {
  _id: string;
  name: string;
  status: Status;
  vk_user_id?: number | null;
  screen_name?: string | null;
  last_seen_at?: string | null;
  completed: number;
  failed: number;
  has_token?: boolean;
  token_expired?: boolean;
  token_expires_at?: string | null;
  daily_limit?: number;
  completed_today?: number;
  created_at: string;
}

export interface AssignmentItem {
  _id: string;
  machine_name: string;
  link_url: string;
  content_kind: string;
  content_preview: string;
  status: Status;
  created_at: string;
  finished_at?: string | null;
  error?: string | null;
  post_url?: string | null;
  result?: unknown;
}

export interface Stats {
  links: { available: number; reserved: number; used: number; dead: number };
  contents: { available: number; reserved: number; used: number };
  machines: { online: number; offline: number; disabled: number };
  assignments: { in_progress: number; completed: number; failed: number; expired: number };
}

export interface WorkerStatus {
  running: boolean;
  mode: WorkMode;
}

export interface LogEntry {
  id: number;
  ts: string;
  level: 'info' | 'warn' | 'error';
  target: string;
  message: string;
}

export const api = {
  login: (username: string, password: string) =>
    request<{ token: string; username: string }>('/api/auth/login', {
      method: 'POST',
      body: JSON.stringify({ username, password })
    }),
  me: () => request<{ username: string }>('/api/me'),
  logout: () => request<null>('/api/auth/logout', { method: 'POST' }),

  stats: () => request<Stats>('/api/stats'),
  workerStatus: () => request<WorkerStatus>('/api/worker'),
  startWorker: () => request<WorkerStatus>('/api/worker/start', { method: 'POST' }),
  stopWorker: () => request<WorkerStatus>('/api/worker/stop', { method: 'POST' }),
  setWorkerMode: (mode: WorkMode) =>
    request<WorkerStatus>('/api/worker/mode', {
      method: 'POST',
      body: JSON.stringify({ mode })
    }),
  logs: (after: number, limit = 300) =>
    request<{ entries: LogEntry[] }>(`/api/logs?after=${after}&limit=${limit}`),

  links: (group?: string) =>
    request<LinkItem[]>(`/api/links${group ? `?group=${encodeURIComponent(group)}` : ''}`),
  linkGroups: () => request<LinkGroup[]>('/api/link-groups'),
  createLinkGroup: (name: string) =>
    request<LinkGroup>('/api/link-groups', {
      method: 'POST',
      body: JSON.stringify({ name })
    }),
  setLinkGroupActive: (name: string, active: boolean) =>
    request<LinkGroup>('/api/link-groups', {
      method: 'PATCH',
      body: JSON.stringify({ name, active })
    }),
  deleteLinkGroup: (name: string) =>
    request<{ name: string; deleted_links: number }>('/api/link-groups', {
      method: 'DELETE',
      body: JSON.stringify({ name })
    }),
  addLink: (url: string, group?: string, kind?: LinkKind) =>
    request<LinkItem>('/api/links', {
      method: 'POST',
      body: JSON.stringify({ url, ...(group ? { group } : {}), ...(kind ? { kind } : {}) })
    }),
  importLinks: (urls: string[], group?: string, kind?: LinkKind) =>
    request<{ inserted: number; skipped: number }>('/api/links/import', {
      method: 'POST',
      body: JSON.stringify({
        urls,
        ...(group ? { group } : {}),
        ...(kind ? { kind } : {})
      })
    }),
  updateLink: (id: string, url: string, group?: string, kind?: LinkKind) =>
    request<LinkItem>(`/api/links/${id}`, {
      method: 'PATCH',
      body: JSON.stringify({ url, ...(group ? { group } : {}), ...(kind ? { kind } : {}) })
    }),
  deleteLink: (id: string) => request<null>(`/api/links/${id}`, { method: 'DELETE' }),

  contents: () => request<ContentItem[]>('/api/contents'),
  addContent: (form: FormData) =>
    request<ContentItem>('/api/contents', { method: 'POST', body: form }),
  updateContent: (id: string, form: FormData) =>
    request<ContentItem>(`/api/contents/${id}/edit`, { method: 'POST', body: form }),
  deleteContent: (id: string) => request<null>(`/api/contents/${id}`, { method: 'DELETE' }),

  machines: () => request<MachineItem[]>('/api/machines'),
  createMachine: (name: string | null, access_token: string, expires_in?: number) =>
    request<{ machine: MachineItem }>('/api/machines', {
      method: 'POST',
      body: JSON.stringify({
        name: name || null,
        access_token,
        ...(expires_in !== undefined ? { expires_in } : {})
      })
    }),
  rotateMachine: (id: string, access_token: string, expires_in?: number) =>
    request<{ machine: MachineItem }>(`/api/machines/${id}/rotate`, {
      method: 'POST',
      body: JSON.stringify({
        access_token,
        ...(expires_in !== undefined ? { expires_in } : {})
      })
    }),
  toggleMachine: (id: string) =>
    request<MachineItem>(`/api/machines/${id}/toggle`, { method: 'POST' }),
  deleteMachine: (id: string) => request<null>(`/api/machines/${id}`, { method: 'DELETE' }),

  setLinkStatus: (id: string, status: Status) =>
    request<LinkItem>(`/api/links/${id}/status`, {
      method: 'POST',
      body: JSON.stringify({ status })
    }),
  setAllLinkStatus: (status: Status) =>
    request<{ updated: number }>('/api/links/bulk-status', {
      method: 'POST',
      body: JSON.stringify({ status })
    }),
  setContentStatus: (id: string, status: Status) =>
    request<ContentItem>(`/api/contents/${id}/status`, {
      method: 'POST',
      body: JSON.stringify({ status })
    }),

  settings: () => request<{ reset_after_secs: number }>('/api/settings'),
  updateSettings: (reset_after_secs: number) =>
    request<{ reset_after_secs: number }>('/api/settings', {
      method: 'PUT',
      body: JSON.stringify({ reset_after_secs })
    }),

  assignments: (options?: { limit?: number; excludeStatus?: string; all?: boolean }) => {
    const params = new URLSearchParams();
    if (options?.all) params.set('limit', '0');
    else if (options?.limit !== undefined) params.set('limit', String(options.limit));
    if (options?.excludeStatus) params.set('exclude_status', options.excludeStatus);
    const query = params.toString();
    return request<AssignmentItem[]>(`/api/assignments${query ? `?${query}` : ''}`);
  },
  exportAssignments: () =>
    request<AssignmentItem[]>('/api/assignments?status=completed&limit=0'),
  clearAssignments: () =>
    request<{ deleted: number }>('/api/assignments', { method: 'DELETE' }),
  deleteAssignment: (id: string) =>
    request<null>(`/api/assignments/${id}`, { method: 'DELETE' }),
  releaseAssignment: (id: string) =>
    request<null>(`/api/assignments/${id}/release`, { method: 'POST' })
};
