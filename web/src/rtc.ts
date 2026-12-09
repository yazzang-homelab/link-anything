import {
  ArbitrationPolicy,
  authQueryUrl,
  detectClientOs,
  DisplayInfo,
  getOrCreateViewerId,
  getSavedDeviceName,
  getSavedToken,
  HostSessionSummary,
  InputRole,
  TransportMode,
} from './api';

export type { TransportMode };

export interface StreamStats {
  transport: string;
  fps: number;
  bitrate_kbps: number;
  width: number;
  height: number;
  rtt_ms?: number | null;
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

export interface RemoteClientCallbacks {
  onState: (state: 'connecting' | 'connected' | 'fallback' | 'disconnected', detail?: string) => void;
  onStats: (stats: StreamStats) => void;
  onClipboard: (text: string) => void;
  onDisplays: (displays: DisplayInfo[]) => void;
  onDisplaySelected?: (sel: DisplaySelectedInfo) => void;
  onSessionState?: (state: SessionStateInfo) => void;
  onViewersUpdated?: (summary: HostSessionSummary) => void;
}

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

export class RemoteStreamClient {
  private ws: WebSocket | null = null;
  private controlWs: WebSocket | null = null;
  private controlSeq = 1;
  private controlStartMs = performance.now();
  private audioWs: WebSocket | null = null;
  private pc: RTCPeerConnection | null = null;
  private dc: RTCDataChannel | null = null;
  private audioCtx: AudioContext | null = null;
  private nextAudioTime = 0;
  private audioEnabled = false;
  private transport: TransportMode = 'auto';
  private activeWsMode: TransportMode = 'ws-tile';
  private closed = false;
  private connGen = 0;
  private rttTimer: number | null = null;
  private rtcVideoWatchdog: number | null = null;
  private lastRttMs: number | undefined;
  private initialDisplayId: string | undefined;
  private webCodecsSupported = false;

  // WebCodecs (0x03) state
  private videoDecoder: VideoDecoder | null = null;
  private decoderCodec = '';
  private decoderW = 0;
  private decoderH = 0;
  private awaitingKeyframe = true;
  private lastH264Seq: number | null = null;
  private lastKeyframeReqMs = 0;
  private h264FallbackTriggered = false;

  // Dirty-tile (0x04) state
  private lastTileSeq: number | null = null;
  private tileCanvas: HTMLCanvasElement | null = null;
  private tileQueue: Promise<void> = Promise.resolve();

  // MJPEG (0x01) busy guard to avoid decoding stale backlogged frames
  private mjpegDecoding = false;

  constructor(
    private videoEl: HTMLVideoElement,
    private canvasEl: HTMLCanvasElement,
    private callbacks: RemoteClientCallbacks,
  ) {}

  setInitialDisplay(displayId: string | undefined): void {
    this.initialDisplayId = displayId || undefined;
  }

  async connect(mode: TransportMode = 'auto', displayId?: string): Promise<void> {
    if (displayId !== undefined) {
      this.initialDisplayId = displayId || undefined;
    }
    this.disconnect();
    this.closed = false;
    const gen = ++this.connGen;
    this.transport = mode;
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

    if (mode === 'web-rtc' || mode === 'auto') {
      if (typeof RTCPeerConnection === 'undefined') {
        if (mode === 'auto') {
          this.connectWs(this.webCodecsSupported ? 'ws-h264' : 'ws-tile', gen);
        } else {
          this.callbacks.onState('disconnected', 'WebRTC unsupported');
        }
        return;
      }

      try {
        await this.connectWebRtc(gen);
      } catch (err) {
        if (this.closed || gen !== this.connGen) return;
        if (mode === 'auto') {
          const fallbackMode: TransportMode = this.webCodecsSupported ? 'ws-h264' : 'ws-tile';
          this.connectWs(fallbackMode, gen);
        } else {
          this.callbacks.onState('disconnected', String(err));
        }
      }
    }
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
      this.callbacks.onState('connected', 'WebRTC H.264');
      this.sendHello(dc, 'web-rtc', false);
      if (this.initialDisplayId) {
        this.sendControl({ type: 'select_display', id: this.initialDisplayId });
      }
      this.startPingLoop();
      if (this.audioEnabled) {
        this.connectAudioWs();
      }
    };

    dc.onmessage = (ev) => {
      if (typeof ev.data === 'string') {
        this.handleControlJson(ev.data);
      }
    };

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
      if (this.closed || gen !== this.connGen) return;
      if (pc.iceConnectionState === 'failed' || pc.iceConnectionState === 'disconnected') {
        if (this.transport === 'auto') {
          this.cleanupWebRtc();
          const fallbackMode: TransportMode = this.webCodecsSupported ? 'ws-h264' : 'ws-tile';
          this.connectWs(fallbackMode, gen);
        } else if (pc.iceConnectionState === 'failed') {
          this.callbacks.onState('disconnected', 'ICE failed');
        }
      }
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

    // If WebRTC ICE stalls or no video frame renders within 3.5s in Auto mode, fall back cleanly to WS.
    if (this.transport === 'auto') {
      if (this.rtcVideoWatchdog !== null) window.clearTimeout(this.rtcVideoWatchdog);
      const clearWatchdog = () => {
        if (this.rtcVideoWatchdog !== null) {
          window.clearTimeout(this.rtcVideoWatchdog);
          this.rtcVideoWatchdog = null;
        }
      };
      this.videoEl.addEventListener('loadeddata', clearWatchdog, { once: true });
      this.videoEl.addEventListener('playing', clearWatchdog, { once: true });
      this.rtcVideoWatchdog = window.setTimeout(() => {
        this.rtcVideoWatchdog = null;
        if (this.closed || gen !== this.connGen) return;
        if (this.videoEl.videoWidth > 0) return;
        this.cleanupWebRtc();
        const fallbackMode: TransportMode = this.webCodecsSupported ? 'ws-h264' : 'ws-tile';
        this.connectWs(fallbackMode, gen);
      }, 3500);
    }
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
      gatedMode === 'ws-h264'
        ? 'WS H.264'
        : gatedMode === 'ws-tile'
          ? 'WS Tile'
          : 'WS MJPEG';

    ws.onopen = () => {
      if (this.closed || gen !== this.connGen) return;
      this.callbacks.onState(
        gatedMode === 'ws-h264' ? 'connected' : 'fallback',
        modeLabel,
      );
      this.sendHello(ws, gatedMode, false);
      if (gatedMode === 'ws-h264' || gatedMode === 'ws-tile' || gatedMode === 'ws-mjpeg') {
        this.sendControl({ type: 'switch_transport', mode: gatedMode, audio_only: false });
      }
      if (this.initialDisplayId) {
        this.sendControl({ type: 'select_display', id: this.initialDisplayId });
      }
      this.startPingLoop();
      if (this.audioEnabled) {
        this.sendControl({ type: 'set_audio', enabled: true });
      }
    };

    ws.onmessage = (ev) => {
      if (this.closed || gen !== this.connGen) return;
      if (typeof ev.data === 'string') {
        this.handleControlJson(ev.data);
      } else if (ev.data instanceof ArrayBuffer) {
        this.handleBinaryFrame(ev.data, gen);
      }
    };

    ws.onclose = () => {
      if (!this.closed && gen === this.connGen) {
        this.callbacks.onState('disconnected');
      }
    };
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
          const stats: StreamStats = {
            transport: String(msg.transport || ''),
            fps: Number(msg.fps || 0),
            bitrate_kbps: Number(msg.bitrate_kbps || 0),
            width: Number(msg.width || 0),
            height: Number(msg.height || 0),
            rtt_ms: msg.rtt_ms ?? this.lastRttMs,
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
        case 'displays_updated':
          this.callbacks.onDisplays(Array.isArray(msg.displays) ? msg.displays : []);
          break;
        case 'display_selected':
          this.callbacks.onDisplaySelected?.({
            id: String(msg.id || ''),
            width: Number(msg.width || 0),
            height: Number(msg.height || 0),
          });
          break;
        case 'session_state': {
          const sid = String(msg.session_id || '');
          if (sid && !this.pc && !this.controlWs && !this.closed) {
            this.connectControlWs(sid);
          }
          this.callbacks.onSessionState?.({
            session_id: sid,
            role: msg.role === 'view_only' ? 'view_only' : 'controller',
            policy:
              msg.policy === 'single_lock' || msg.policy === 'host_priority'
                ? msg.policy
                : 'shared',
            lock_holder: msg.lock_holder ?? null,
            active_display: String(msg.active_display || ''),
            encoder_backend: String(msg.encoder_backend || ''),
            capture_backend: String(msg.capture_backend || ''),
            viewer_count: Number(msg.viewer_count || 0),
          });
          break;
        }
        case 'viewers_updated':
          if (msg.summary) {
            this.callbacks.onViewersUpdated?.(msg.summary as HostSessionSummary);
          }
          break;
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

  private handleMjpegFrame(buf: ArrayBuffer, gen: number): void {
    if (this.mjpegDecoding) return;
    this.mjpegDecoding = true;
    const jpegSlice = new Uint8Array(buf, 13);
    const blob = new Blob([jpegSlice], { type: 'image/jpeg' });
    createImageBitmap(blob)
      .then((bmp) => {
        try {
          if (this.closed || gen !== this.connGen) return;
          this.showCanvas();
          if (this.canvasEl.width !== bmp.width || this.canvasEl.height !== bmp.height) {
            this.canvasEl.width = bmp.width;
            this.canvasEl.height = bmp.height;
          }
          this.canvasEl.getContext('2d')?.drawImage(bmp, 0, 0);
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
      decoder.decode(chunk);
      this.lastH264Seq = seq;
    } catch {
      this.fallbackToTile('WebCodecs decode error');
    }
  }

  private configureH264Decoder(codec: string, width: number, height: number, gen: number): void {
    if (!this.videoDecoder || this.videoDecoder.state === 'closed') {
      this.videoDecoder = new VideoDecoder({
        output: (frame) => {
          try {
            if (this.closed || gen !== this.connGen) return;
            this.showCanvas();
            if (
              this.canvasEl.width !== frame.displayWidth ||
              this.canvasEl.height !== frame.displayHeight
            ) {
              this.canvasEl.width = frame.displayWidth;
              this.canvasEl.height = frame.displayHeight;
            }
            const ctx = this.canvasEl.getContext('2d');
            ctx?.drawImage(frame, 0, 0);
          } finally {
            frame.close();
          }
        },
        error: () => {
          if (this.closed || gen !== this.connGen) return;
          this.fallbackToTile('WebCodecs error');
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
        optimizeForLatency: true,
      });
    } catch {
      this.fallbackToTile('WebCodecs unsupported config');
    }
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
    const flags = view.getUint8(1);
    const isFullReset = (flags & 0x01) !== 0;
    const seq = view.getUint32(2, false);
    const baseSeq = view.getUint32(6, false);
    const fbW = view.getUint16(10, false);
    const fbH = view.getUint16(12, false);
    const tileCount = view.getUint16(22, false);

    if (fbW === 0 || fbH === 0) return;

    if (!isFullReset && (this.lastTileSeq === null || baseSeq !== this.lastTileSeq)) {
      this.lastTileSeq = null;
      this.requestKeyframeThrottled();
      return;
    }
    this.lastTileSeq = seq;

    if (tileCount === 0 && !isFullReset) return;

    interface ParsedTile {
      x: number;
      y: number;
      w: number;
      h: number;
      codec: number;
      payload: Uint8Array;
    }

    const tiles: ParsedTile[] = [];
    let offset = 24;
    for (let i = 0; i < tileCount; i++) {
      if (offset + 13 > buf.byteLength) {
        this.lastTileSeq = null;
        this.requestKeyframeThrottled();
        return;
      }
      const x = view.getUint16(offset, false);
      const y = view.getUint16(offset + 2, false);
      const w = view.getUint16(offset + 4, false);
      const h = view.getUint16(offset + 6, false);
      const codec = view.getUint8(offset + 8);
      const payloadLen = view.getUint32(offset + 9, false);
      offset += 13;
      if (offset + payloadLen > buf.byteLength) {
        this.lastTileSeq = null;
        this.requestKeyframeThrottled();
        return;
      }
      const payload = new Uint8Array(buf, offset, payloadLen);
      tiles.push({ x, y, w, h, codec, payload });
      offset += payloadLen;
    }

    this.tileQueue = this.tileQueue
      .then(async () => {
        if (this.closed || gen !== this.connGen) return;

        if (!this.tileCanvas) {
          this.tileCanvas = document.createElement('canvas');
        }
        if (this.tileCanvas.width !== fbW || this.tileCanvas.height !== fbH) {
          this.tileCanvas.width = fbW;
          this.tileCanvas.height = fbH;
        }
        const offCtx = this.tileCanvas.getContext('2d');
        if (!offCtx) return;

        if (isFullReset && tiles.length === 0) {
          offCtx.clearRect(0, 0, fbW, fbH);
        }

        const decodedBitmaps = await Promise.all(
          tiles.map(async (tile) => {
            if (tile.codec === 1 || tile.codec === 2) {
              const mime = tile.codec === 1 ? 'image/png' : 'image/jpeg';
              const copy = new Uint8Array(tile.payload.byteLength);
              copy.set(tile.payload);
              const bmp = await createImageBitmap(new Blob([copy], { type: mime }));
              return bmp;
            }
            return null;
          }),
        );

        try {
          if (this.closed || gen !== this.connGen) return;
          for (let i = 0; i < tiles.length; i++) {
            const tile = tiles[i];
            const bmp = decodedBitmaps[i];
            if (tile.codec === 0) {
              const expected = tile.w * tile.h * 4;
              if (tile.w > 0 && tile.h > 0 && tile.payload.byteLength >= expected) {
                const rgba = new Uint8ClampedArray(expected);
                rgba.set(tile.payload.subarray(0, expected));
                const imgData = new ImageData(rgba, tile.w, tile.h);
                offCtx.putImageData(imgData, tile.x, tile.y);
              }
            } else if (bmp) {
              offCtx.drawImage(bmp, tile.x, tile.y);
            }
          }

          this.showCanvas();
          if (this.canvasEl.width !== fbW || this.canvasEl.height !== fbH) {
            this.canvasEl.width = fbW;
            this.canvasEl.height = fbH;
          }
          this.canvasEl.getContext('2d')?.drawImage(this.tileCanvas, 0, 0);
        } finally {
          for (const bmp of decodedBitmaps) {
            bmp?.close();
          }
        }
      })
      .catch(() => {
        this.lastTileSeq = null;
        this.requestKeyframeThrottled();
      });
  }

  private showCanvas(): void {
    if (this.videoEl.style.display !== 'none') {
      this.videoEl.style.display = 'none';
    }
    if (this.canvasEl.style.display !== 'block') {
      this.canvasEl.style.display = 'block';
    }
  }

  private requestKeyframeThrottled(): void {
    const now = performance.now();
    if (now - this.lastKeyframeReqMs < 400) return;
    this.lastKeyframeReqMs = now;
    this.sendControl({ type: 'request_keyframe' });
  }

  private playPcm16(pcmBuf: ArrayBuffer, rate: number, channels: number): void {
    if (channels <= 0 || rate <= 0) return;
    if (!this.audioCtx) {
      this.audioCtx = new AudioContext({ sampleRate: rate });
      this.nextAudioTime = this.audioCtx.currentTime;
    }
    if (this.audioCtx.state === 'suspended') {
      this.audioCtx.resume().catch(() => {});
    }
    const i16 = new Int16Array(pcmBuf);
    const frames = Math.floor(i16.length / channels);
    if (frames <= 0) return;

    const audioBuffer = this.audioCtx.createBuffer(channels, frames, rate);
    for (let ch = 0; ch < channels; ch++) {
      const out = audioBuffer.getChannelData(ch);
      for (let i = 0; i < frames; i++) {
        out[i] = i16[i * channels + ch] / 32768;
      }
    }
    const src = this.audioCtx.createBufferSource();
    src.buffer = audioBuffer;
    src.connect(this.audioCtx.destination);
    const now = this.audioCtx.currentTime;
    if (this.nextAudioTime < now || this.nextAudioTime > now + 0.25) {
      this.nextAudioTime = now + 0.02;
    }
    src.start(this.nextAudioTime);
    this.nextAudioTime += audioBuffer.duration;
  }

  setAudio(enabled: boolean): void {
    this.audioEnabled = enabled;
    if (!enabled && this.audioCtx) {
      this.audioCtx.close().catch(() => {});
      this.audioCtx = null;
    }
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
    if (this.audioWs) return;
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

  private connectControlWs(sessionId: string): void {
    if (this.controlWs || this.closed) return;
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const base = authQueryUrl('/ws/control');
    const sep = base.includes('?') ? '&' : '?';
    const ws = new WebSocket(`${proto}//${location.host}${base}${sep}session_id=${encodeURIComponent(sessionId)}`);
    ws.binaryType = 'arraybuffer';
    this.controlWs = ws;
    ws.onmessage = (ev) => {
      if (ev.data instanceof ArrayBuffer && ev.data.byteLength >= 14) {
        const view = new DataView(ev.data);
        if (view.getUint8(0) === 0x06) {
          const sentTs = view.getUint32(6, false);
          const nowTs = Math.round(performance.now() - this.controlStartMs) >>> 0;
          const rtt = (nowTs - sentTs) >>> 0;
          if (rtt < 10000) {
            this.lastRttMs = rtt;
          }
        }
      }
    };
    ws.onclose = () => {
      if (this.controlWs === ws) {
        this.controlWs = null;
      }
    };
    ws.onerror = () => {
      if (this.controlWs === ws) {
        this.controlWs = null;
      }
    };
  }

  private encodeBinaryControlInput(msg: { type: string; [key: string]: unknown }): Uint8Array | null {
    if (msg.type !== 'input') return null;
    const ev = msg as { kind?: string; [k: string]: unknown };
    const seq = (this.controlSeq++ >>> 0);
    const ts = Math.round(performance.now() - this.controlStartMs) >>> 0;
    const te = new TextEncoder();

    if (ev.kind === 'mouse_move_abs') {
      const disp = typeof ev.display_id === 'string' ? te.encode(ev.display_id).slice(0, 255) : new Uint8Array(0);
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
    if (ev.kind === 'ime_toggle') {
      const buf = new ArrayBuffer(10);
      const v = new DataView(buf);
      v.setUint8(0, 0x05);
      v.setUint8(1, 6);
      v.setUint32(2, seq, false);
      v.setUint32(6, ts, false);
      return new Uint8Array(buf);
    }
    return null;
  }

  sendControl = (msg: { type: string; [key: string]: unknown }): void => {
    if (this.dc && this.dc.readyState === 'open') {
      this.dc.send(JSON.stringify(msg));
      return;
    }
    if (this.controlWs && this.controlWs.readyState === WebSocket.OPEN && msg.type === 'input') {
      const bin = this.encodeBinaryControlInput(msg);
      if (bin) {
        this.controlWs.send(bin);
        return;
      }
      this.controlWs.send(JSON.stringify(msg));
      return;
    }
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(msg));
    }
  };

  getActiveTransportLabel(): string {
    if (this.pc && this.dc?.readyState === 'open') return 'web-rtc';
    return this.activeWsMode;
  }

  private startPingLoop(): void {
    if (this.rttTimer !== null) window.clearInterval(this.rttTimer);
    this.rttTimer = window.setInterval(() => {
      this.sendControl({ type: 'ping', ts: Math.round(performance.now()) });
    }, 2000);
  }

  private cleanupWebRtc(): void {
    if (this.rtcVideoWatchdog !== null) {
      window.clearTimeout(this.rtcVideoWatchdog);
      this.rtcVideoWatchdog = null;
    }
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
    this.mjpegDecoding = false;
    this.tileQueue = Promise.resolve();
  }

  disconnect(): void {
    this.closed = true;
    this.connGen++;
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
    if (this.audioCtx) {
      this.audioCtx.close().catch(() => {});
      this.audioCtx = null;
    }
  }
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
