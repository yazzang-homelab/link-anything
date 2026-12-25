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
  /** This device may watch and read, but not control the PC or change anything. */
  view_only?: boolean;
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
  view_only?: boolean;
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

/** iPadOS introduces itself as a Mac; only the touch screen gives it away. */
function isIpad(): boolean {
  return (
    /ipad/i.test(navigator.userAgent) ||
    (/macintosh/i.test(navigator.userAgent) && navigator.maxTouchPoints > 1)
  );
}

export function detectClientOs(): string {
  const ua = navigator.userAgent.toLowerCase();
  if (/iphone|ipod/.test(ua) || isIpad()) return 'ios';
  if (/android/.test(ua)) return 'android';
  if (/mac os x/.test(ua)) return 'macos';
  if (/windows/.test(ua)) return 'windows';
  if (/linux/.test(ua)) return 'linux';
  return 'web';
}

/** A name people recognise in the PC's device list, unlike `navigator.platform` ("Linux armv8l"). */
export function defaultDeviceName(): string {
  switch (detectClientOs()) {
    case 'ios':
      return isIpad() ? 'iPad' : 'iPhone';
    case 'android': {
      const model = /Android [^;)]*; ([^;)]+)/.exec(navigator.userAgent)?.[1];
      const name = model?.replace(/ Build\/.*$/, '').trim();
      return name && name !== 'K' ? name : 'Android';
    }
    case 'macos':
      return 'Mac';
    case 'windows':
      return 'Windows PC';
    case 'linux':
      return 'Linux PC';
    default:
      return 'Web Browser';
  }
}

export function getSavedDeviceName(): string {
  return localStorage.getItem('link_device_name') || defaultDeviceName();
}

export function setSavedDeviceName(name: string): void {
  localStorage.setItem('link_device_name', name);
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

export function authQueryUrl(path: string): string {
  const token = getSavedToken() || '';
  const sep = path.includes('?') ? '&' : '?';
  return `${path}${sep}token=${encodeURIComponent(token)}`;
}

/** A request that the host refused (`status` is the HTTP code) or never answered (`status` 0). */
export class ApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
    this.name = 'ApiError';
  }
}

let loginRejectedHandler: (() => void) | null = null;

/** Runs when the host has answered 401 and no newer login is saved. May run more than once. */
export function setLoginRejectedHandler(handler: () => void): void {
  loginRejectedHandler = handler;
}

/**
 * The only place that forgets a login on its own: the host has answered 401 to it. A newer login
 * that was saved while the request was on its way stays.
 */
function forgetRejectedToken(rejected: string | null): void {
  if (rejected && rejected === getSavedToken()) setSavedToken(null);
}

async function send(url: string, init: RequestInit, token: string | null): Promise<Response> {
  const headers = new Headers(init.headers || {});
  if (token) headers.set('Authorization', `Bearer ${token}`);
  if (init.body && !(init.body instanceof FormData) && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }
  try {
    return await fetch(url, { ...init, headers });
  } catch {
    throw new ApiError(0, 'The PC did not answer');
  }
}

/** The host's own explanation: `{"error": "…"}`, or the plain body. */
export function errorMessageFrom(body: string, status: number): string {
  try {
    const parsed = JSON.parse(body) as { error?: unknown };
    if (parsed.error) return String(parsed.error);
  } catch {
    // Not JSON: use the text as it is.
  }
  return body.trim().slice(0, 300) || `HTTP ${status}`;
}

async function readBody<T>(res: Response): Promise<T> {
  if (!res.ok) {
    throw new ApiError(res.status, errorMessageFrom(await res.text().catch(() => ''), res.status));
  }
  const ct = res.headers.get('content-type') || '';
  return (ct.includes('application/json') ? await res.json() : await res.text()) as T;
}

async function sendWithLogin(url: string, init: RequestInit): Promise<Response> {
  const token = getSavedToken();
  const res = await send(url, init, token);
  if (res.status === 401) {
    forgetRejectedToken(token);
    if (!getSavedToken()) loginRejectedHandler?.();
    throw new ApiError(401, 'Unauthorized');
  }
  return res;
}

export async function apiFetch<T>(url: string, init: RequestInit = {}): Promise<T> {
  return readBody<T>(await sendWithLogin(url, init));
}

export type HostProbe =
  | { kind: 'ok' | 'remote_disabled'; host: HostInfo }
  | { kind: 'unauthorized' }
  | { kind: 'unreachable' };

/**
 * Finds out why a connection failed, which browsers do not tell for WebSockets. A host that is
 * still starting (5xx) counts as unreachable, so that callers keep trying.
 */
export async function probeHost(timeoutMs = 4000): Promise<HostProbe> {
  const abort = new AbortController();
  const timer = window.setTimeout(() => abort.abort(), timeoutMs);
  const token = getSavedToken();
  try {
    const res = await send('/api/host', { signal: abort.signal, cache: 'no-store' }, token);
    if (res.status === 401) {
      forgetRejectedToken(token);
      return { kind: 'unauthorized' };
    }
    const host = await readBody<HostInfo>(res);
    if (!host?.permissions) return { kind: 'unreachable' };
    return { kind: host.permissions.allow_remote ? 'ok' : 'remote_disabled', host };
  } catch {
    return { kind: 'unreachable' };
  } finally {
    window.clearTimeout(timer);
  }
}

export interface PairResponse {
  status: 'approved' | 'pending';
  token?: string;
  request_id?: string;
  host?: HostInfo;
}

// Pairing calls carry no login: a 401 there means "wrong code", never "login expired".

export async function pairWithCode(code: string, deviceName: string): Promise<PairResponse> {
  const init: RequestInit = {
    method: 'POST',
    body: JSON.stringify({
      code,
      device_id: getOrCreateViewerId(),
      device_name: deviceName,
      os: detectClientOs(),
    }),
  };
  return readBody<PairResponse>(await send('/api/auth/pair', init, null));
}

export async function pollApproval(requestId: string): Promise<PairResponse> {
  const url = `/api/auth/pair/status?request_id=${encodeURIComponent(requestId)}`;
  return readBody<PairResponse>(await send(url, { cache: 'no-store' }, null));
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

const PREVIEW_BYTES = 64 * 1024;

export interface TextPreview {
  text: string;
  truncated: boolean;
}

/** Loads the beginning of a text file. `legacyEncoding` is used when the file is not UTF-8. */
export async function fetchTextPreview(
  path: string,
  size: number,
  legacyEncoding: string,
): Promise<TextPreview> {
  // A range on an empty file is answered with 416.
  if (size === 0) return { text: '', truncated: false };
  const res = await sendWithLogin(`/api/files/download?path=${encodeURIComponent(path)}`, {
    headers: { Range: `bytes=0-${PREVIEW_BYTES - 1}` },
  });
  if (!res.ok) await readBody(res);
  const bytes = new Uint8Array(await res.arrayBuffer()).subarray(0, PREVIEW_BYTES);
  const truncated = size > bytes.byteLength;
  return { text: decodeText(bytes, truncated, legacyEncoding), truncated };
}

function decodeText(bytes: Uint8Array, truncated: boolean, legacyEncoding: string): string {
  // `stream` keeps a character that was cut off at the end from counting as an error.
  const opts = { stream: truncated };
  if (bytes[0] === 0xff && bytes[1] === 0xfe) return new TextDecoder('utf-16le').decode(bytes, opts);
  if (bytes[0] === 0xfe && bytes[1] === 0xff) return new TextDecoder('utf-16be').decode(bytes, opts);
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes, opts);
  } catch {
    return new TextDecoder(legacyEncoding).decode(bytes, opts);
  }
}

/** The last part of a path of the PC, with either kind of slash. */
export function baseName(path: string): string {
  return path.split(/[/\\]+/).filter(Boolean).pop() ?? path;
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

export function escapeHtml(s: unknown): string {
  return String(s ?? '').replace(
    /[&<>"']/g,
    (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c] || c),
  );
}
