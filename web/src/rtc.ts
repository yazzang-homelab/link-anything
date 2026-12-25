import {
  ArbitrationPolicy,
  authQueryUrl,
  detectClientOs,
  DisplayInfo,
  getOrCreateViewerId,
  getSavedDeviceName,
  getSavedToken,
  InputRole,
  TransportMode,
} from './api';

export type { TransportMode };

/** Mirrors `link_protocol::MAX_CLIPBOARD_BYTES`; larger texts are rejected by the host. */
export const MAX_CLIPBOARD_BYTES = 4 * 1024 * 1024;

export interface StreamStats {
  transport: string;
  fps: number;
  bitrate_kbps: number;
  width: number;
  height: number;
  rtt_ms?: number | null;
  input_rtt_ms?: number | null;
  host_exec_ms?: number | null;
  decode_ms?: number | null;
  dropped_frames: number;
  codec?: string | null;
  encoder_backend?: string | null;
  encode_ms?: number | null;
}

export interface SessionStateInfo {
  session_id: string;
  role: InputRole;
  policy: ArbitrationPolicy;
  lock_holder?: string | null;
  active_display: string;
  encoder_backend: string;
  capture_backend: string;
  viewer_count: number;
}

export interface DisplaySelectedInfo {
  id: string;
  width: number;
  height: number;
}

export type StreamState = 'connecting' | 'connected' | 'fallback' | 'disconnected';
export type SessionEndReason = 'kicked' | 'revoked' | 'remote_disabled';
export type CaptureState = 'live' | 'locked' | 'awaiting_permission' | 'denied' | 'unavailable';

export interface QualitySettings {
  preset: string;
  fps?: number;
  max_edge?: number;
  bitrate_kbps?: number;
}

export interface RemoteClientCallbacks {
  onState: (state: StreamState, detail?: string) => void;
  /** The host is about to close this session on purpose. */
  onSessionEnded: (reason: SessionEndReason) => void;
  onCaptureState: (state: CaptureState, detail: string) => void;
  /** The first picture of this connection was painted. */
  onFirstFrame: () => void;
  onMediaSize: (width: number, height: number) => void;
  /** The host has let go of every key and button that this device held. */
  onInputReset: () => void;
  onStats: (stats: StreamStats) => void;
  onClipboard: (text: string) => void;
  onDisplays: (displays: DisplayInfo[]) => void;
  onDisplaySelected: (sel: DisplaySelectedInfo) => void;
  onSessionState: (state: SessionStateInfo) => void;
}

const PING_MS = 2000;
/** The input channel is reopened when it stays silent for this long while the picture still comes. */
const INPUT_SILENCE_MS = 8000;
const INPUT_REOPEN_MAX_MS = 8000;
/** Hosts capture sound at this rate. */
const AUDIO_RATE = 48000;

export async function isWebCodecsH264Supported(): Promise<boolean> {
  if (typeof window === 'undefined' || !window.isSecureContext) {
    return false;
  }
  if (typeof VideoDecoder === 'undefined' || typeof VideoDecoder.isConfigSupported !== 'function') {
    return false;
  }
  try {
    const res = await VideoDecoder.isConfigSupported({
      codec: 'avc1.42e01f',
      optimizeForLatency: true,
    });
    return Boolean(res?.supported);
  } catch {
    return false;
  }
}

/** So many small changes may wait to be decoded. With more, one complete picture is quicker. */
const MAX_TILE_FRAMES = 6;

interface Tile {
  x: number;
  y: number;
  w: number;
  h: number;
  codec: number;
  payload: Uint8Array<ArrayBuffer>;
}

/** A picture, or what the canvas shows somewhere else already. */
type TilePicture = ImageBitmap | ImageData | { fromX: number; fromY: number };

interface TileFrame {
  width: number;
  height: number;
  /** Everything before it is of no more use. */
  complete: boolean;
  tiles: Tile[];
  arrivedMs: number;
}

export class RemoteStreamClient {
  private ws: WebSocket | null = null;
  private controlWs: WebSocket | null = null;
  private controlSeq = 1;
  private controlStartMs = performance.now();
  private readonly te = new TextEncoder();
  private audioWs: WebSocket | null = null;
  private pc: RTCPeerConnection | null = null;
  private dc: RTCDataChannel | null = null;
  private audioCtx: AudioContext | null = null;
  private nextAudioTime = 0;
  private audioEnabled = false;
  private activeWsMode: TransportMode = 'ws-tile';
  private closed = false;
  private connGen = 0;
  private rttTimer: number | null = null;
  private lastRttMs: number | undefined;
  private lastInputRttMs: number | undefined;
  private lastHostExecMs: number | undefined;
  private lastDecodeMs: number | undefined;

  // What the user chose. Sent again on every connection.
  private displayId: string | undefined;
  private quality: QualitySettings | null = null;
  /** Our `select_display` is not answered yet, so the display in `session_state` is outdated. */
  private displayPending = false;

  private sessionId = '';
  private lastMainRxMs = 0;
  private lastInputRxMs = 0;
  private inputReopenTimer: number | null = null;
  private inputReopenTries = 0;
  private framePainted = false;
  private webCodecsSupported = false;
  private canvasCtx: CanvasRenderingContext2D | null = null;

  // WebCodecs (0x03) state
  private videoDecoder: VideoDecoder | null = null;
  private decoderCodec = '';
  private decoderW = 0;
  private decoderH = 0;
  private awaitingKeyframe = true;
  private lastH264Seq: number | null = null;
  private lastKeyframeReqMs = 0;
  private h264FallbackTriggered = false;
  private lastH264FeedMs = 0;
  /** Chrome takes this as an order: without a hardware decoder it refuses, instead of using another. */
  private acceleration: HardwareAcceleration = 'prefer-hardware';

  // Tiles (0x04)
  private lastTileSeq: number | null = null;
  /** Not decoded yet; the first one may be in work. */
  private tileFrames: TileFrame[] = [];
  private tilesDecoding = false;

  /** The host may change between H.264 and tiles. Pictures of the other kind that come late are old. */
  private newestPicture: 'h264' | 'tiles' | null = null;

  // MJPEG (0x01) busy guard to avoid decoding stale backlogged frames
  private mjpegDecoding = false;

  constructor(
    private videoEl: HTMLVideoElement,
    private canvasEl: HTMLCanvasElement,
    private callbacks: RemoteClientCallbacks,
  ) {
    videoEl.addEventListener('resize', this.onVideoFrame);
    videoEl.addEventListener('playing', this.onVideoFrame);
    // If the graphics driver starts over, the canvas is empty, and tiles only bring what changed.
    canvasEl.oncontextrestored = () => this.requestKeyframeThrottled();
  }

  private readonly onVideoFrame = (): void => {
    if (!this.pc || this.videoEl.videoWidth === 0) return;
    this.callbacks.onMediaSize(this.videoEl.videoWidth, this.videoEl.videoHeight);
    this.markFrame();
  };

  private markFrame(): void {
    if (this.framePainted) return;
    this.framePainted = true;
    this.callbacks.onFirstFrame();
  }

  /** `performance.now()` of the last message on the link that carries the picture. */
  get lastHeardMs(): number {
    return this.lastMainRxMs;
  }

  /** Before the first connection: which display to show. */
  setInitialDisplay(displayId: string | undefined): void {
    this.displayId = displayId || undefined;
  }

  selectDisplay(displayId: string): void {
    this.displayId = displayId;
    this.displayPending = true;
    this.sendControl({ type: 'select_display', id: displayId });
  }

  setQuality(quality: QualitySettings): void {
    this.quality = quality;
    this.sendControl({ type: 'set_quality', ...quality });
  }

  async connect(mode: TransportMode = 'auto'): Promise<void> {
    this.closeLink();
    this.closed = false;
    const gen = ++this.connGen;
    this.callbacks.onState('connecting');

    this.webCodecsSupported = await isWebCodecsH264Supported();
    if (this.closed || gen !== this.connGen) return;

    if (mode === 'ws-mjpeg' || mode === 'ws-tile') {
      this.connectWs(mode, gen);
      return;
    }

    if (mode === 'ws-h264') {
      if (this.webCodecsSupported) {
        this.connectWs('ws-h264', gen);
      } else {
        this.connectWs('ws-tile', gen);
      }
      return;
    }

    if (mode === 'auto') {
      // Direct WSS in Auto mode eliminates 1.5s ICE gathering and Safari/WKWebView's
      // 80-250ms WebRTC <video> jitter buffer while letting the host pick optimal ws-h264 or ws-tile.
      this.connectWs('auto', gen);
      return;
    }

    if (mode === 'web-rtc') {
      if (typeof RTCPeerConnection === 'undefined') {
        this.linkClosed(gen, 'WebRTC unsupported');
        return;
      }

      try {
        await this.connectWebRtc(gen);
      } catch (err) {
        this.linkClosed(gen, String(err));
      }
    }
  }

  private linkClosed(gen: number, detail?: string): void {
    if (this.closed || gen !== this.connGen) return;
    this.closeLink();
    this.callbacks.onState('disconnected', detail);
  }

  /** Tells the host what the user chose, right after `hello`. */
  private sendChoices(): void {
    if (this.quality) this.sendControl({ type: 'set_quality', ...this.quality });
    if (this.displayId) this.selectDisplay(this.displayId);
    this.startPingLoop();
  }

  private async connectWebRtc(gen: number): Promise<void> {
    const token = getSavedToken() || '';
    const iceRes = await fetch('/api/remote/ice-config', {
      headers: { Authorization: `Bearer ${token}` },
    }).catch(() => null);
    const iceJson = iceRes && iceRes.ok ? await iceRes.json() : { iceServers: [] };

    if (this.closed || gen !== this.connGen) return;

    const pc = new RTCPeerConnection({
      iceServers: iceJson.iceServers || [],
    });
    this.pc = pc;

    pc.addTransceiver('video', { direction: 'recvonly' });
    const dc = pc.createDataChannel('control', { ordered: true });
    this.dc = dc;

    dc.onopen = () => {
      if (this.closed || gen !== this.connGen) return;
      this.lastMainRxMs = performance.now();
      this.callbacks.onState('connected', 'WebRTC H.264');
      this.sendHello(dc, 'web-rtc', false);
      this.sendChoices();
      if (this.audioEnabled) {
        this.connectAudioWs();
      }
    };

    dc.onmessage = (ev) => {
      if (this.closed || gen !== this.connGen) return;
      this.lastMainRxMs = performance.now();
      if (typeof ev.data === 'string') {
        this.handleControlJson(ev.data);
      }
    };

    dc.onclose = () => this.linkClosed(gen, 'Data channel closed');

    pc.ontrack = (ev) => {
      if (this.closed || gen !== this.connGen) return;
      const rx = ev.receiver as (RTCRtpReceiver & { playoutDelayHint?: number }) | undefined;
      if (rx && 'playoutDelayHint' in rx) {
        try {
          rx.playoutDelayHint = 0;
        } catch {
          // ignore if browser rejects assignment
        }
      }
      if (ev.streams && ev.streams[0]) {
        this.videoEl.srcObject = ev.streams[0];
      } else {
        this.videoEl.srcObject = new MediaStream([ev.track]);
      }
      this.videoEl.style.display = 'block';
      this.canvasEl.style.display = 'none';
      this.videoEl.play().catch(() => {});
    };

    pc.oniceconnectionstatechange = () => {
      if (pc.iceConnectionState === 'failed') this.linkClosed(gen, 'ICE failed');
    };

    const offer = await pc.createOffer();
    await pc.setLocalDescription(offer);
    await waitForIceGathering(pc, 1500);

    if (this.closed || gen !== this.connGen) return;

    const answerRes = await fetch('/api/remote/webrtc/offer', {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Authorization: `Bearer ${token}`,
      },
      body: JSON.stringify({
        viewer_id: getOrCreateViewerId(),
        sdp: pc.localDescription?.sdp || offer.sdp,
      }),
    });

    if (!answerRes.ok) {
      throw new Error(`WebRTC offer failed (${answerRes.status})`);
    }
    const { sdp } = (await answerRes.json()) as { sdp: string };
    if (this.closed || gen !== this.connGen) return;
    await pc.setRemoteDescription({ type: 'answer', sdp });
  }

  private connectWs(preferredMode: TransportMode, gen: number): void {
    const gatedMode: TransportMode =
      preferredMode === 'ws-h264' && !this.webCodecsSupported ? 'ws-tile' : preferredMode;
    this.activeWsMode = gatedMode;
    this.resetCodecs();

    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const wsUrl = `${proto}//${location.host}${authQueryUrl('/ws/remote')}`;
    const ws = new WebSocket(wsUrl);
    ws.binaryType = 'arraybuffer';
    this.ws = ws;

    this.videoEl.style.display = 'none';
    this.canvasEl.style.display = 'block';

    const modeLabel =
      gatedMode === 'auto'
        ? 'WS Auto'
        : gatedMode === 'ws-h264'
          ? 'WS H.264'
          : gatedMode === 'ws-tile'
            ? 'WS Tile'
            : 'WS MJPEG';

    ws.onopen = () => {
      if (this.closed || gen !== this.connGen) return;
      this.lastMainRxMs = performance.now();
      this.callbacks.onState(
        gatedMode === 'ws-mjpeg' ? 'fallback' : 'connected',
        modeLabel,
      );
      this.sendHello(ws, gatedMode, false);
      if (gatedMode === 'ws-h264' || gatedMode === 'ws-tile' || gatedMode === 'ws-mjpeg') {
        this.sendControl({ type: 'switch_transport', mode: gatedMode, audio_only: false });
      }
      this.sendChoices();
      if (this.audioEnabled) {
        this.sendControl({ type: 'set_audio', enabled: true });
      }
    };

    ws.onmessage = (ev) => {
      if (this.closed || gen !== this.connGen) return;
      this.lastMainRxMs = performance.now();
      if (typeof ev.data === 'string') {
        this.handleControlJson(ev.data);
      } else if (ev.data instanceof ArrayBuffer) {
        this.handleBinaryFrame(ev.data, gen);
      }
    };

    ws.onclose = () => this.linkClosed(gen);
  }

  private sendHello(
    target: WebSocket | RTCDataChannel,
    preferredTransport: TransportMode,
    audioOnly: boolean,
  ): void {
    const msg = JSON.stringify({
      type: 'hello',
      viewer_id: getOrCreateViewerId(),
      device_name: getSavedDeviceName(),
      os: detectClientOs(),
      supports_h264: audioOnly ? false : this.webCodecsSupported,
      supports_tile: audioOnly ? false : true,
      supports_tile_moves: audioOnly ? false : true,
      preferred_transport: preferredTransport,
      audio_only: audioOnly,
    });
    if (target instanceof WebSocket) {
      if (target.readyState === WebSocket.OPEN) target.send(msg);
    } else if (target.readyState === 'open') {
      target.send(msg);
    }
  }

  private handleControlJson(raw: string): void {
    try {
      const msg = JSON.parse(raw);
      switch (msg.type) {
        case 'stats': {
          const transportStr = String(msg.transport || '');
          if (
            transportStr === 'ws-h264' ||
            transportStr === 'ws-tile' ||
            transportStr === 'ws-mjpeg'
          ) {
            this.activeWsMode = transportStr;
          }
          const stats: StreamStats = {
            transport: transportStr,
            fps: Number(msg.fps || 0),
            bitrate_kbps: Number(msg.bitrate_kbps || 0),
            width: Number(msg.width || 0),
            height: Number(msg.height || 0),
            rtt_ms: msg.rtt_ms ?? this.lastInputRttMs ?? this.lastRttMs,
            input_rtt_ms: this.lastInputRttMs ?? null,
            host_exec_ms: this.lastHostExecMs ?? null,
            decode_ms: this.lastDecodeMs ?? null,
            dropped_frames: Number(msg.dropped_frames || 0),
            codec: msg.codec ?? null,
            encoder_backend: msg.encoder_backend ?? null,
            encode_ms: msg.encode_ms ?? null,
          };
          this.callbacks.onStats(stats);
          break;
        }
        case 'clipboard_data':
          this.callbacks.onClipboard(String(msg.text || ''));
          break;
        case 'displays_updated': {
          const displays: DisplayInfo[] = Array.isArray(msg.displays) ? msg.displays : [];
          // A display that was unplugged is never confirmed.
          if (!displays.some((d) => d.id === this.displayId)) this.displayPending = false;
          this.callbacks.onDisplays(displays);
          break;
        }
        case 'display_selected':
          this.displayId = String(msg.id || '');
          this.displayPending = false;
          this.callbacks.onDisplaySelected({
            id: this.displayId,
            width: Number(msg.width || 0),
            height: Number(msg.height || 0),
          });
          break;
        case 'session_ended':
          this.callbacks.onSessionEnded(
            msg.reason === 'revoked' || msg.reason === 'remote_disabled' ? msg.reason : 'kicked',
          );
          break;
        case 'capture_state':
          this.callbacks.onCaptureState(msg.state as CaptureState, String(msg.detail ?? ''));
          break;
        case 'session_state': {
          const sid = String(msg.session_id || '');
          if (sid && sid !== this.sessionId) {
            this.sessionId = sid;
            this.openInputWs();
          }
          this.callbacks.onSessionState({
            session_id: sid,
            role: msg.role === 'view_only' ? 'view_only' : 'controller',
            policy:
              msg.policy === 'single_lock' || msg.policy === 'host_priority'
                ? msg.policy
                : 'shared',
            lock_holder: msg.lock_holder ?? null,
            active_display: this.displayPending ? '' : String(msg.active_display || ''),
            encoder_backend: String(msg.encoder_backend || ''),
            capture_backend: String(msg.capture_backend || ''),
            viewer_count: Number(msg.viewer_count || 0),
          });
          break;
        }
        case 'ping':
          if (typeof msg.ts === 'number') {
            this.sendControl({ type: 'pong', ts: msg.ts });
          }
          break;
        case 'pong':
          if (typeof msg.ts === 'number') {
            this.lastRttMs = Math.max(0, Math.round(performance.now() - msg.ts));
          }
          break;
        default:
          break;
      }
    } catch {
      // ignore malformed messages
    }
  }

  private handleBinaryFrame(buf: ArrayBuffer, gen: number): void {
    if (buf.byteLength < 1) return;
    const view = new DataView(buf);
    const kind = view.getUint8(0);

    if (kind === 0x01 && buf.byteLength > 13) {
      this.handleMjpegFrame(buf, gen);
    } else if (kind === 0x02 && buf.byteLength > 6 && this.audioEnabled) {
      const rate = view.getUint32(1, false);
      const channels = view.getUint8(5);
      this.playPcm16(buf.slice(6), rate, channels);
    } else if (kind === 0x03 && buf.byteLength > 18) {
      this.handleH264Frame(buf, view, gen);
    } else if (kind === 0x04 && buf.byteLength >= 24) {
      this.handleTileDeltaFrame(buf, view, gen);
    }
  }

  private getCanvasCtx(): CanvasRenderingContext2D | null {
    if (!this.canvasCtx) {
      this.canvasCtx = this.canvasEl.getContext('2d', {
        alpha: false,
        desynchronized: true,
      } as CanvasRenderingContext2DSettings);
    }
    return this.canvasCtx;
  }

  private handleMjpegFrame(buf: ArrayBuffer, gen: number): void {
    if (this.mjpegDecoding) return;
    this.mjpegDecoding = true;
    const t0 = performance.now();
    const jpegSlice = new Uint8Array(buf, 13);
    const blob = new Blob([jpegSlice], { type: 'image/jpeg' });
    createImageBitmap(blob)
      .then((bmp) => {
        try {
          if (this.closed || gen !== this.connGen) return;
          this.showCanvas(bmp.width, bmp.height);
          this.getCanvasCtx()?.drawImage(bmp, 0, 0);
          this.lastDecodeMs = Math.round((performance.now() - t0) * 10) / 10;
        } finally {
          bmp.close();
        }
      })
      .catch(() => {})
      .finally(() => {
        this.mjpegDecoding = false;
      });
  }

  private handleH264Frame(buf: ArrayBuffer, view: DataView, gen: number): void {
    if (!this.webCodecsSupported) {
      this.fallbackToTile('Insecure context');
      return;
    }

    const flags = view.getUint8(1);
    const isKey = (flags & 0x01) !== 0;
    const seq = view.getUint32(2, false);
    const w = view.getUint16(6, false);
    const h = view.getUint16(8, false);
    const tsMs = Number(view.getBigUint64(10, false));
    const annexB = new Uint8Array(buf, 18);

    if (w === 0 || h === 0 || annexB.byteLength === 0) return;

    // Detect sequence discontinuities on delta frames before feeding decoder
    if (this.lastH264Seq !== null && !isKey && seq !== ((this.lastH264Seq + 1) >>> 0)) {
      this.awaitingKeyframe = true;
      this.requestKeyframeThrottled();
    }

    const spsCodec = extractAvcCodecFromAnnexB(annexB);
    const targetCodec = spsCodec || this.decoderCodec || 'avc1.42e01f';

    if (
      !this.videoDecoder ||
      this.videoDecoder.state === 'closed' ||
      this.decoderW !== w ||
      this.decoderH !== h ||
      (spsCodec !== null && spsCodec !== this.decoderCodec)
    ) {
      if (!isKey && !spsCodec) {
        this.awaitingKeyframe = true;
        this.requestKeyframeThrottled();
        return;
      }
      this.configureH264Decoder(targetCodec, w, h, gen);
    }

    const decoder = this.videoDecoder;
    if (!decoder || decoder.state !== 'configured') {
      return;
    }

    if (this.awaitingKeyframe) {
      if (!isKey) {
        this.requestKeyframeThrottled();
        return;
      }
      this.awaitingKeyframe = false;
    }

    if (decoder.decodeQueueSize > 2) {
      this.awaitingKeyframe = true;
      this.lastH264Seq = null;
      this.requestKeyframeThrottled();
      return;
    }

    try {
      const chunk = new EncodedVideoChunk({
        type: isKey ? 'key' : 'delta',
        timestamp: tsMs * 1000,
        data: annexB,
      });
      this.lastH264FeedMs = performance.now();
      this.newestPicture = 'h264';
      decoder.decode(chunk);
      this.lastH264Seq = seq;
    } catch {
      this.decoderFailed('WebCodecs decode error');
    }
  }

  private configureH264Decoder(codec: string, width: number, height: number, gen: number): void {
    if (!this.videoDecoder || this.videoDecoder.state === 'closed') {
      this.videoDecoder = new VideoDecoder({
        output: (frame) => {
          try {
            if (this.closed || gen !== this.connGen || this.newestPicture !== 'h264') return;
            this.showCanvas(frame.displayWidth, frame.displayHeight);
            this.getCanvasCtx()?.drawImage(frame, 0, 0);
            if (this.lastH264FeedMs > 0) {
              this.lastDecodeMs = Math.round((performance.now() - this.lastH264FeedMs) * 10) / 10;
            }
          } finally {
            frame.close();
          }
        },
        error: () => {
          if (this.closed || gen !== this.connGen) return;
          this.decoderFailed('WebCodecs error');
        },
      });
    } else if (this.videoDecoder.state === 'configured') {
      try {
        this.videoDecoder.reset();
      } catch {
        // ignore reset failure and reconfigure
      }
    }

    this.decoderCodec = codec;
    this.decoderW = width;
    this.decoderH = height;
    this.awaitingKeyframe = true;
    this.lastH264Seq = null;

    try {
      this.videoDecoder.configure({
        codec,
        codedWidth: width,
        codedHeight: height,
        hardwareAcceleration: this.acceleration,
        optimizeForLatency: true,
      });
    } catch {
      this.decoderFailed('WebCodecs unsupported config');
    }
  }

  /** Tries any decoder of the browser before giving up H.264. The next keyframe sets it up. */
  private decoderFailed(reason: string): void {
    if (this.acceleration === 'no-preference') {
      this.fallbackToTile(reason);
      return;
    }
    this.acceleration = 'no-preference';
    this.closeVideoDecoder();
    this.requestKeyframeThrottled();
  }

  private fallbackToTile(reason: string): void {
    if (this.h264FallbackTriggered || this.closed) return;
    this.h264FallbackTriggered = true;
    this.closeVideoDecoder();
    this.activeWsMode = 'ws-tile';
    this.callbacks.onState('fallback', `WS Tile (${reason})`);
    this.sendControl({ type: 'switch_transport', mode: 'ws-tile', audio_only: false });
    this.sendControl({ type: 'request_keyframe' });
  }

  private handleTileDeltaFrame(buf: ArrayBuffer, view: DataView, gen: number): void {
    const complete = (view.getUint8(1) & 0x01) !== 0;
    const seq = view.getUint32(2, false);
    const baseSeq = view.getUint32(6, false);
    const width = view.getUint16(10, false);
    const height = view.getUint16(12, false);
    if (width === 0 || height === 0) return;

    const tiles = complete || baseSeq === this.lastTileSeq ? parseTiles(buf, view) : null;
    if (!tiles || (!complete && this.tileFrames.length >= MAX_TILE_FRAMES)) {
      this.tilesLost();
      return;
    }
    this.lastTileSeq = seq;
    this.newestPicture = 'tiles';
    // The frame in work is finished in any case. Otherwise a device that takes longer to decode than
    // new pictures take to arrive would never show any.
    if (complete) this.tileFrames.length = 0;
    this.tileFrames.push({ width, height, complete, tiles, arrivedMs: performance.now() });
    if (!this.tilesDecoding) void this.decodeTiles(gen);
  }

  private tilesLost(): void {
    this.lastTileSeq = null;
    this.requestKeyframeThrottled();
  }

  private async decodeTiles(gen: number): Promise<void> {
    this.tilesDecoding = true;
    try {
      for (let frame = this.tileFrames.shift(); frame; frame = this.tileFrames.shift()) {
        const pictures = await Promise.allSettled(frame.tiles.map(decodeTile));
        const current = !this.closed && gen === this.connGen;
        if (current && pictures.some((p) => p.status === 'rejected')) {
          this.tilesLost();
        } else if (current && this.newestPicture === 'tiles') {
          this.paintTiles(frame, pictures);
        }
        for (const picture of pictures) {
          if (picture.status === 'fulfilled' && picture.value instanceof ImageBitmap) {
            picture.value.close();
          }
        }
        if (!current) return;
      }
    } finally {
      // After a new connection, somebody else is at work already.
      if (gen === this.connGen) this.tilesDecoding = false;
    }
  }

  private paintTiles(
    frame: TileFrame,
    pictures: PromiseSettledResult<TilePicture>[],
  ): void {
    this.showCanvas(frame.width, frame.height);
    const ctx = this.getCanvasCtx();
    if (!ctx) return;
    // Some phones smooth even what is not scaled, by a few hundredths of a pixel. While scrolling, the
    // same text is moved again and again, and would become blurred.
    ctx.imageSmoothingEnabled = false;
    pictures.forEach((picture, i) => {
      if (picture.status !== 'fulfilled') return;
      const { x, y, w, h } = frame.tiles[i];
      const { value } = picture;
      if (value instanceof ImageData) ctx.putImageData(value, x, y);
      else if (value instanceof ImageBitmap) ctx.drawImage(value, x, y);
      else ctx.drawImage(ctx.canvas, value.fromX, value.fromY, w, h, x, y, w, h);
    });
    // H.264 has fewer colors than pixels, and looks better with it.
    ctx.imageSmoothingEnabled = true;
    this.lastDecodeMs = Math.round((performance.now() - frame.arrivedMs) * 10) / 10;
  }

  /** Prepares the canvas for a picture of this size that is painted right after. */
  private showCanvas(width: number, height: number): void {
    if (this.videoEl.style.display !== 'none') {
      this.videoEl.style.display = 'none';
    }
    if (this.canvasEl.style.display !== 'block') {
      this.canvasEl.style.display = 'block';
    }
    if (this.canvasEl.width !== width || this.canvasEl.height !== height) {
      this.canvasEl.width = width;
      this.canvasEl.height = height;
      this.callbacks.onMediaSize(width, height);
    }
    this.markFrame();
  }

  private requestKeyframeThrottled(): void {
    const now = performance.now();
    if (now - this.lastKeyframeReqMs < 150) return;
    this.lastKeyframeReqMs = now;
    this.sendControl({ type: 'request_keyframe' });
  }

  private playPcm16(pcmBuf: ArrayBuffer, rate: number, channels: number): void {
    if (channels <= 0 || rate <= 0) return;
    const audioCtx = this.openAudio(rate);
    const i16 = new Int16Array(pcmBuf);
    const frames = Math.floor(i16.length / channels);
    if (frames <= 0) return;

    const audioBuffer = audioCtx.createBuffer(channels, frames, rate);
    for (let ch = 0; ch < channels; ch++) {
      const out = audioBuffer.getChannelData(ch);
      for (let i = 0; i < frames; i++) {
        out[i] = i16[i * channels + ch] / 32768;
      }
    }
    const src = audioCtx.createBufferSource();
    src.buffer = audioBuffer;
    src.connect(audioCtx.destination);
    const now = audioCtx.currentTime;
    if (this.nextAudioTime < now || this.nextAudioTime > now + 0.25) {
      this.nextAudioTime = now + 0.02;
    }
    src.start(this.nextAudioTime);
    this.nextAudioTime += audioBuffer.duration;
  }

  private openAudio(rate: number): AudioContext {
    if (!this.audioCtx) {
      this.audioCtx = new AudioContext({ sampleRate: rate });
      this.nextAudioTime = this.audioCtx.currentTime;
    }
    if (this.audioCtx.state !== 'running') {
      this.audioCtx.resume().catch(() => {});
    }
    return this.audioCtx;
  }

  private closeAudio(): void {
    this.audioCtx?.close().catch(() => {});
    this.audioCtx = null;
  }

  /** Call from a click: phones only allow sound that starts there. */
  setAudio(enabled: boolean): void {
    this.audioEnabled = enabled;
    if (enabled) this.openAudio(AUDIO_RATE);
    else this.closeAudio();
    this.sendControl({ type: 'set_audio', enabled });
    if (enabled && this.pc && !this.audioWs) {
      // Attach audio-only WS sidecar in WebRTC mode without registering a duplicate viewer session.
      this.connectAudioWs();
    } else if (!enabled && this.audioWs) {
      this.audioWs.close();
      this.audioWs = null;
    }
  }

  private connectAudioWs(): void {
    if (this.audioWs || this.closed) return;
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const ws = new WebSocket(`${proto}//${location.host}${authQueryUrl('/ws/remote')}`);
    ws.binaryType = 'arraybuffer';
    this.audioWs = ws;
    ws.onopen = () => {
      this.sendHello(ws, 'web-rtc', true);
      ws.send(JSON.stringify({ type: 'switch_transport', mode: 'web-rtc', audio_only: true }));
      ws.send(JSON.stringify({ type: 'set_audio', enabled: true }));
    };
    ws.onmessage = (ev) => {
      if (ev.data instanceof ArrayBuffer) {
        const view = new DataView(ev.data);
        if (ev.data.byteLength > 6 && view.getUint8(0) === 0x02 && this.audioEnabled) {
          this.playPcm16(ev.data.slice(6), view.getUint32(1, false), view.getUint8(5));
        }
      }
    };
    ws.onclose = () => {
      if (this.audioWs === ws) {
        this.audioWs = null;
      }
    };
  }

  /**
   * Opens the fast channel for input. Only with the id of the running session: the host would take
   * any other id for a new session without a picture.
   */
  private openInputWs(): void {
    if (this.inputReopenTimer !== null) {
      window.clearTimeout(this.inputReopenTimer);
      this.inputReopenTimer = null;
    }
    this.controlWs?.close();
    if (this.closed || !this.sessionId) return;
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const base = authQueryUrl('/ws/control');
    const sep = base.includes('?') ? '&' : '?';
    const ws = new WebSocket(`${proto}//${location.host}${base}${sep}session_id=${encodeURIComponent(this.sessionId)}`);
    ws.binaryType = 'arraybuffer';
    this.controlWs = ws;
    this.lastInputRxMs = performance.now();
    ws.onmessage = (ev) => {
      if (this.controlWs !== ws) return;
      this.lastInputRxMs = performance.now();
      this.inputReopenTries = 0;
      if (typeof ev.data === 'string') {
        // Ordered clipboard readback replies (`clipboard_data`) and host notices.
        this.handleControlJson(ev.data);
        return;
      }
      if (ev.data instanceof ArrayBuffer && ev.data.byteLength >= 14) {
        const view = new DataView(ev.data);
        if (view.getUint8(0) === 0x06) {
          const sentTs = view.getUint32(6, false);
          const hostExecUs = view.getUint32(10, false);
          const nowTs = Math.round(performance.now() - this.controlStartMs) >>> 0;
          const rtt = (nowTs - sentTs) >>> 0;
          if (rtt < 10000) {
            this.lastRttMs = rtt;
            this.lastInputRttMs = rtt;
          }
          this.lastHostExecMs = Math.round((hostExecUs / 1000) * 100) / 100;
        }
      }
    };
    ws.onclose = () => this.inputWsClosed(ws);
  }

  private inputWsClosed(ws: WebSocket): void {
    if (this.controlWs !== ws) return;
    this.controlWs = null;
    if (this.closed) return;
    this.callbacks.onInputReset();
    const delay = Math.min(INPUT_REOPEN_MAX_MS, 500 * 2 ** this.inputReopenTries++);
    this.inputReopenTimer = window.setTimeout(() => {
      this.inputReopenTimer = null;
      this.openInputWs();
    }, delay);
  }

  private encodeBinaryControlInput(msg: { type: string; [key: string]: unknown }): Uint8Array | null {
    if (msg.type === 'clipboard_set' || msg.type === 'clipboard_get') {
      return this.encodeBinaryClipboard(msg);
    }
    if (msg.type !== 'input') return null;
    const ev = msg as { kind?: string; [k: string]: unknown };
    const seq = this.controlSeq++ >>> 0;
    const ts = Math.round(performance.now() - this.controlStartMs) >>> 0;
    const te = this.te;

    if (ev.kind === 'mouse_move_abs') {
      const disp =
        typeof ev.display_id === 'string' ? te.encode(ev.display_id).slice(0, 255) : new Uint8Array(0);
      const buf = new ArrayBuffer(15 + disp.byteLength);
      const v = new DataView(buf);
      v.setUint8(0, 0x05);
      v.setUint8(1, 1);
      v.setUint32(2, seq, false);
      v.setUint32(6, ts, false);
      v.setUint16(10, Math.round(Math.max(0, Math.min(1, Number(ev.x || 0))) * 65535), false);
      v.setUint16(12, Math.round(Math.max(0, Math.min(1, Number(ev.y || 0))) * 65535), false);
      v.setUint8(14, disp.byteLength);
      new Uint8Array(buf, 15).set(disp);
      return new Uint8Array(buf);
    }
    if (ev.kind === 'mouse_move_rel') {
      const buf = new ArrayBuffer(18);
      const v = new DataView(buf);
      v.setUint8(0, 0x05);
      v.setUint8(1, 2);
      v.setUint32(2, seq, false);
      v.setUint32(6, ts, false);
      v.setFloat32(10, Number(ev.dx || 0), false);
      v.setFloat32(14, Number(ev.dy || 0), false);
      return new Uint8Array(buf);
    }
    if (ev.kind === 'mouse_button') {
      const btn = ev.button === 'right' ? 1 : ev.button === 'middle' ? 2 : 0;
      const down = ev.down ? 1 : 0;
      const hasPos = typeof ev.x === 'number' && typeof ev.y === 'number';
      const disp =
        typeof ev.display_id === 'string' ? te.encode(ev.display_id).slice(0, 255) : new Uint8Array(0);
      const buf = new ArrayBuffer(18 + disp.byteLength);
      const v = new DataView(buf);
      v.setUint8(0, 0x05);
      v.setUint8(1, 3);
      v.setUint32(2, seq, false);
      v.setUint32(6, ts, false);
      v.setUint8(10, btn);
      v.setUint8(11, down);
      v.setUint8(12, hasPos ? 1 : 0);
      v.setUint16(
        13,
        hasPos ? Math.round(Math.max(0, Math.min(1, Number(ev.x))) * 65535) : 0,
        false,
      );
      v.setUint16(
        15,
        hasPos ? Math.round(Math.max(0, Math.min(1, Number(ev.y))) * 65535) : 0,
        false,
      );
      v.setUint8(17, disp.byteLength);
      new Uint8Array(buf, 18).set(disp);
      return new Uint8Array(buf);
    }
    if (ev.kind === 'mouse_scroll') {
      const buf = new ArrayBuffer(18);
      const v = new DataView(buf);
      v.setUint8(0, 0x05);
      v.setUint8(1, 4);
      v.setUint32(2, seq, false);
      v.setUint32(6, ts, false);
      v.setFloat32(10, Number(ev.dx || 0), false);
      v.setFloat32(14, Number(ev.dy || 0), false);
      return new Uint8Array(buf);
    }
    if (ev.kind === 'key') {
      const codeStr = typeof ev.code === 'string' ? ev.code : '';
      const codeBytes = te.encode(codeStr).slice(0, 255);
      const mods = (ev.modifiers || {}) as {
        ctrl?: boolean;
        alt?: boolean;
        shift?: boolean;
        meta?: boolean;
      };
      let modBits = 0;
      if (mods.ctrl) modBits |= 0x01;
      if (mods.alt) modBits |= 0x02;
      if (mods.shift) modBits |= 0x04;
      if (mods.meta) modBits |= 0x08;
      const buf = new ArrayBuffer(13 + codeBytes.byteLength);
      const v = new DataView(buf);
      v.setUint8(0, 0x05);
      v.setUint8(1, 5);
      v.setUint32(2, seq, false);
      v.setUint32(6, ts, false);
      v.setUint8(10, ev.down ? 1 : 0);
      v.setUint8(11, modBits);
      v.setUint8(12, codeBytes.byteLength);
      new Uint8Array(buf, 13).set(codeBytes);
      return new Uint8Array(buf);
    }
    if (ev.kind === 'ime_toggle') {
      const buf = new ArrayBuffer(10);
      const v = new DataView(buf);
      v.setUint8(0, 0x05);
      v.setUint8(1, 6);
      v.setUint32(2, seq, false);
      v.setUint32(6, ts, false);
      return new Uint8Array(buf);
    }
    if (ev.kind === 'text') {
      const textBytes = te.encode(typeof ev.text === 'string' ? ev.text : '').slice(0, 65535);
      const buf = new ArrayBuffer(12 + textBytes.byteLength);
      const v = new DataView(buf);
      v.setUint8(0, 0x05);
      v.setUint8(1, 7);
      v.setUint32(2, seq, false);
      v.setUint32(6, ts, false);
      v.setUint16(10, textBytes.byteLength, false);
      new Uint8Array(buf, 12).set(textBytes);
      return new Uint8Array(buf);
    }
    return null;
  }

  /**
   * Clipboard ops ride the ordered binary input stream (kinds 8/9) so a `clipboard_set` lands
   * before the forwarded paste shortcut and a readback runs after the forwarded copy.
   */
  private encodeBinaryClipboard(msg: { type: string; [key: string]: unknown }): Uint8Array | null {
    const seq = this.controlSeq++ >>> 0;
    const ts = Math.round(performance.now() - this.controlStartMs) >>> 0;
    if (msg.type === 'clipboard_get') {
      const buf = new ArrayBuffer(10);
      const v = new DataView(buf);
      v.setUint8(0, 0x05);
      v.setUint8(1, 9);
      v.setUint32(2, seq, false);
      v.setUint32(6, ts, false);
      return new Uint8Array(buf);
    }
    const textBytes = this.te.encode(typeof msg.text === 'string' ? msg.text : '');
    if (textBytes.byteLength > MAX_CLIPBOARD_BYTES) return null;
    const buf = new ArrayBuffer(14 + textBytes.byteLength);
    const v = new DataView(buf);
    v.setUint8(0, 0x05);
    v.setUint8(1, 8);
    v.setUint32(2, seq, false);
    v.setUint32(6, ts, false);
    v.setUint32(10, textBytes.byteLength, false);
    new Uint8Array(buf, 14).set(textBytes);
    return new Uint8Array(buf);
  }

  sendControl = (msg: { type: string; [key: string]: unknown }): void => {
    const ordered =
      msg.type === 'input' || msg.type === 'clipboard_set' || msg.type === 'clipboard_get';
    if (this.controlWs && this.controlWs.readyState === WebSocket.OPEN && ordered) {
      const bin = this.encodeBinaryControlInput(msg);
      if (bin) {
        this.controlWs.send(bin);
        return;
      }
      this.controlWs.send(JSON.stringify(msg));
      return;
    }
    if (msg.kind === 'mouse_button' && typeof msg.x === 'number') {
      // Without the fast channel the host does not read the position of a click.
      const { x, y, display_id } = msg;
      this.sendMain({ type: 'input', kind: 'mouse_move_abs', x, y, display_id });
    }
    this.sendMain(msg);
  };

  /** Sends on the link that carries the picture. */
  private sendMain(msg: { type: string; [key: string]: unknown }): void {
    if (this.dc && this.dc.readyState === 'open') {
      this.dc.send(JSON.stringify(msg));
      return;
    }
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(msg));
    }
  }

  getActiveTransportLabel(): string {
    if (this.pc && this.dc?.readyState === 'open') return 'web-rtc';
    return this.activeWsMode;
  }

  private startPingLoop(): void {
    if (this.rttTimer !== null) window.clearInterval(this.rttTimer);
    let last = performance.now();
    this.rttTimer = window.setInterval(() => {
      const now = performance.now();
      const suspended = now - last > PING_MS * 2;
      last = now;
      const input = this.controlWs;
      if (
        input &&
        !suspended &&
        now - this.lastInputRxMs > INPUT_SILENCE_MS &&
        now - this.lastMainRxMs < PING_MS * 2
      ) {
        // The picture still arrives, but the input channel is dead.
        input.close();
        this.inputWsClosed(input);
      }
      this.ping();
    }, PING_MS);
  }

  /** Asks both channels for a sign of life. */
  ping(): void {
    const msg = { type: 'ping', ts: Math.round(performance.now()) };
    this.sendMain(msg);
    if (this.controlWs?.readyState === WebSocket.OPEN) this.controlWs.send(JSON.stringify(msg));
  }

  private cleanupWebRtc(): void {
    if (this.dc) {
      this.dc.close();
      this.dc = null;
    }
    if (this.pc) {
      this.pc.close();
      this.pc = null;
    }
    this.videoEl.srcObject = null;
  }

  private closeVideoDecoder(): void {
    if (this.videoDecoder) {
      try {
        if (this.videoDecoder.state !== 'closed') {
          this.videoDecoder.close();
        }
      } catch {
        // ignore close errors
      }
      this.videoDecoder = null;
    }
    this.decoderCodec = '';
    this.decoderW = 0;
    this.decoderH = 0;
    this.awaitingKeyframe = true;
    this.lastH264Seq = null;
  }

  private resetCodecs(): void {
    this.h264FallbackTriggered = false;
    this.closeVideoDecoder();
    this.lastTileSeq = null;
    this.tileFrames = [];
    this.tilesDecoding = false;
    this.newestPicture = null;
    this.mjpegDecoding = false;
  }

  disconnect(): void {
    this.closeLink();
    this.closeAudio();
  }

  dispose(): void {
    this.disconnect();
    this.videoEl.removeEventListener('resize', this.onVideoFrame);
    this.videoEl.removeEventListener('playing', this.onVideoFrame);
  }

  /** Ends the connection. The last picture stays, and so does the permission to play sound. */
  closeLink(): void {
    this.closed = true;
    this.connGen++;
    this.sessionId = '';
    this.framePainted = false;
    this.displayPending = false;
    this.inputReopenTries = 0;
    if (this.inputReopenTimer !== null) {
      window.clearTimeout(this.inputReopenTimer);
      this.inputReopenTimer = null;
    }
    if (this.rttTimer !== null) {
      window.clearInterval(this.rttTimer);
      this.rttTimer = null;
    }
    this.cleanupWebRtc();
    if (this.ws) {
      this.ws.close();
      this.ws = null;
    }
    if (this.controlWs) {
      this.controlWs.close();
      this.controlWs = null;
    }
    if (this.audioWs) {
      this.audioWs.close();
      this.audioWs = null;
    }
    this.resetCodecs();
  }
}

/** The tiles of a packet, or null if it is damaged. */
function parseTiles(buf: ArrayBuffer, view: DataView): Tile[] | null {
  const tiles: Tile[] = [];
  let at = 24;
  for (let i = view.getUint16(22, false); i > 0; i--) {
    if (at + 13 > buf.byteLength) return null;
    const length = view.getUint32(at + 9, false);
    if (at + 13 + length > buf.byteLength) return null;
    tiles.push({
      x: view.getUint16(at, false),
      y: view.getUint16(at + 2, false),
      w: view.getUint16(at + 4, false),
      h: view.getUint16(at + 6, false),
      codec: view.getUint8(at + 8),
      payload: new Uint8Array(buf, at + 13, length),
    });
    at += 13 + length;
  }
  return tiles;
}

async function decodeTile({ codec, payload, w, h }: Tile): Promise<TilePicture> {
  if (codec === 0) return new ImageData(new Uint8ClampedArray(payload.slice(0, w * h * 4)), w, h);
  if (codec === 3) {
    const from = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
    return { fromX: from.getUint16(0, false), fromY: from.getUint16(2, false) };
  }
  const type = codec === 1 ? 'image/png' : 'image/jpeg';
  return createImageBitmap(new Blob([payload], { type }));
}

function extractAvcCodecFromAnnexB(data: Uint8Array): string | null {
  const len = data.byteLength;
  let i = 0;
  while (i + 3 < len) {
    let scLen = 0;
    if (data[i] === 0 && data[i + 1] === 0 && data[i + 2] === 1) {
      scLen = 3;
    } else if (i + 4 < len && data[i] === 0 && data[i + 1] === 0 && data[i + 2] === 0 && data[i + 3] === 1) {
      scLen = 4;
    }
    if (scLen === 0) {
      i++;
      continue;
    }
    const nalStart = i + scLen;
    if (nalStart >= len) break;
    const nalType = data[nalStart] & 0x1f;
    if (nalType === 7 && nalStart + 3 < len) {
      const pp = data[nalStart + 1].toString(16).padStart(2, '0');
      const cc = data[nalStart + 2].toString(16).padStart(2, '0');
      const ll = data[nalStart + 3].toString(16).padStart(2, '0');
      return `avc1.${pp}${cc}${ll}`;
    }
    i = nalStart + 1;
  }
  return null;
}

function waitForIceGathering(pc: RTCPeerConnection, timeoutMs: number): Promise<void> {
  if (pc.iceGatheringState === 'complete') return Promise.resolve();
  return new Promise((resolve) => {
    const timer = window.setTimeout(resolve, timeoutMs);
    pc.addEventListener('icegatheringstatechange', () => {
      if (pc.iceGatheringState === 'complete') {
        window.clearTimeout(timer);
        resolve();
      }
    });
  });
}
