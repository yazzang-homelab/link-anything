export type TransportMode = 'auto' | 'web-rtc' | 'ws-mjpeg' | 'ws-h264' | 'ws-tile';

export type InputRole = 'controller' | 'view_only';

export type ArbitrationPolicy = 'shared' | 'single_lock' | 'host_priority';

export interface DisplayInfo {
  id: string;
  name: string;
  width: number;
  height: number;
  x: number;
  y: number;
  scale: number;
  primary: boolean;
}

export interface HostPermissions {
  allow_remote: boolean;
  allow_files: boolean;
  allow_file_write: boolean;
  allow_clipboard: boolean;
  allow_audio: boolean;
}

export interface HostCapabilities {
  os: string;
  capture_backend: string;
  input_backend: string;
  audio_available: boolean;
  clipboard_available: boolean;
  webrtc_h264: boolean;
  ffmpeg_available: boolean;
  hw_encoders: string[];
}

export interface HostInfo {
  host_id: string;
  name: string;
  version: string;
  os: string;
  displays: DisplayInfo[];
  capabilities: HostCapabilities;
  permissions: HostPermissions;
}

export interface ViewerSessionInfo {
  session_id: string;
  device_id: string;
  device_name: string;
  os: string;
  transport: string;
  display_id: string;
  role: InputRole;
  has_input_lock: boolean;
  fps: number;
  bitrate_kbps: number;
  rtt_ms?: number | null;
  dropped_frames: number;
  connected_at: number;
  last_input_at?: number | null;
}

export interface HostSessionSummary {
  policy: ArbitrationPolicy;
  lock_holder_session_id?: string | null;
  encoder_backend: string;
  capture_backend: string;
  viewers: ViewerSessionInfo[];
}

export interface FileEntry {
  name: string;
  path: string;
  is_dir: boolean;
  size: number;
  modified_ts?: number;
  mime: string;
  is_image: boolean;
  is_video: boolean;
  is_pdf: boolean;
  is_text: boolean;
}

export interface FileListResponse {
  path: string;
  parent?: string;
  entries: FileEntry[];
  writable: boolean;
}

export interface FavoriteEntry {
  label: string;
  path: string;
}

export interface SubtitleTrack {
  id: string;
  label: string;
  lang: string;
  path: string;
  format: string;
}

export interface ResumeState {
  path: string;
  position_sec: number;
  duration_sec?: number;
  updated_at: number;
}

export interface VideoItem {
  name: string;
  path: string;
  size: number;
  modified_ts?: number;
  extension: string;
  native_playable: boolean;
  transmux_available: boolean;
  subtitles: SubtitleTrack[];
  resume?: ResumeState;
}

export interface TrustedDevice {
  device_id: string;
  name: string;
  os: string;
  public_key_b64: string;
  fingerprint: string;
  created_at: number;
  last_seen: number;
}

export interface PendingApproval {
  request_id: string;
  device_id: string;
  device_name: string;
  os: string;
  remote_addr: string;
  created_at: number;
}

export interface DiscoveredHost {
  host_id: string;
  name: string;
  os: string;
  addresses: string[];
  port: number;
  tls: boolean;
  version: string;
}

function randomHex(bytes: number): string {
  const arr = new Uint8Array(bytes);
  crypto.getRandomValues(arr);
  return Array.from(arr, (b) => b.toString(16).padStart(2, '0')).join('');
}

export function getOrCreateViewerId(): string {
  const key = 'link_viewer_id';
  let id = localStorage.getItem(key);
  if (!id) {
    id = `web-${randomHex(8)}`;
    localStorage.setItem(key, id);
  }
  return id;
}

export function getSavedDeviceName(): string {
  return localStorage.getItem('link_device_name') || navigator.platform || 'Web Viewer';
}

export function getSavedToken(): string | null {
  return localStorage.getItem('link_session_token');
}

export function setSavedToken(token: string | null): void {
  if (token) {
    localStorage.setItem('link_session_token', token);
  } else {
    localStorage.removeItem('link_session_token');
  }
}

export function detectClientOs(): string {
  const ua = navigator.userAgent.toLowerCase();
  if (/iphone|ipad|ipod/.test(ua)) return 'ios';
  if (/android/.test(ua)) return 'android';
  if (/mac os x/.test(ua)) return 'macos';
  if (/windows/.test(ua)) return 'windows';
  if (/linux/.test(ua)) return 'linux';
  return 'web';
}

export function authQueryUrl(path: string): string {
  const token = getSavedToken() || '';
  const sep = path.includes('?') ? '&' : '?';
  return `${path}${sep}token=${encodeURIComponent(token)}`;
}

export async function apiFetch<T>(url: string, init: RequestInit = {}): Promise<T> {
  const headers = new Headers(init.headers || {});
  const token = getSavedToken();
  if (token) {
    headers.set('Authorization', `Bearer ${token}`);
  }
  if (init.body && !(init.body instanceof FormData) && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }

  const res = await fetch(url, { ...init, headers });
  if (res.status === 401) {
    setSavedToken(null);
    throw new Error('UNAUTHORIZED');
  }
  if (!res.ok) {
    const txt = await res.text();
    let msg = txt;
    try {
      const parsed = JSON.parse(txt);
      if (parsed.error) msg = parsed.error;
    } catch {
      // keep raw text
    }
    throw new Error(msg || `HTTP ${res.status}`);
  }
  const ct = res.headers.get('content-type') || '';
  if (ct.includes('application/json')) {
    return (await res.json()) as T;
  }
  return (await res.text()) as unknown as T;
}

export interface PairResponse {
  status: 'approved' | 'pending';
  token?: string;
  request_id?: string;
  host?: HostInfo;
}

export async function pairWithCode(code: string, deviceName: string): Promise<PairResponse> {
  return apiFetch<PairResponse>('/api/auth/pair', {
    method: 'POST',
    body: JSON.stringify({
      code,
      device_id: getOrCreateViewerId(),
      device_name: deviceName,
      os: detectClientOs(),
    }),
  });
}

export async function pollApproval(requestId: string): Promise<PairResponse> {
  return apiFetch<PairResponse>(`/api/auth/pair/status?request_id=${encodeURIComponent(requestId)}`);
}

export async function fetchHostInfo(): Promise<HostInfo> {
  return apiFetch<HostInfo>('/api/host');
}

export async function fetchRemoteDisplays(): Promise<DisplayInfo[]> {
  return apiFetch<DisplayInfo[]>('/api/remote/displays');
}

export async function fetchRemoteSessions(): Promise<HostSessionSummary> {
  return apiFetch<HostSessionSummary>('/api/remote/sessions');
}

export async function setArbitrationPolicy(policy: ArbitrationPolicy): Promise<HostSessionSummary> {
  return apiFetch<HostSessionSummary>('/api/remote/sessions/policy', {
    method: 'POST',
    body: JSON.stringify({ policy }),
  });
}

export async function setSessionRole(
  sessionId: string,
  role: InputRole,
  grantLock?: boolean,
): Promise<unknown> {
  const body: { role: InputRole; grant_lock?: boolean } = { role };
  if (grantLock !== undefined) {
    body.grant_lock = grantLock;
  }
  return apiFetch(`/api/remote/sessions/${encodeURIComponent(sessionId)}/role`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export async function kickSession(sessionId: string): Promise<unknown> {
  return apiFetch(`/api/remote/sessions/${encodeURIComponent(sessionId)}`, {
    method: 'DELETE',
  });
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let v = bytes;
  let i = -1;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(v >= 10 ? 1 : 2)} ${units[i]}`;
}

export function formatDuration(sec?: number): string {
  if (!sec || !Number.isFinite(sec)) return '0:00';
  const s = Math.floor(sec);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = s % 60;
  if (h > 0) return `${h}:${String(m).padStart(2, '0')}:${String(r).padStart(2, '0')}`;
  return `${m}:${String(r).padStart(2, '0')}`;
}

export function escapeHtml(s: string): string {
  return s.replace(
    /[&<>"']/g,
    (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c] || c),
  );
}
