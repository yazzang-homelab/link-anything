import { authQueryUrl, getOrCreateViewerId } from './api';
import { DisplayInfo } from './api';

export type TransportKind = 'auto' | 'webrtc' | 'ws-mjpeg';

export interface StreamStats {
  transport: string;
  fps: number;
  bitrate_kbps: number;
  width: number;
  height: number;
  rtt_ms?: number;
  dropped_frames: number;
}

export interface RemoteClientCallbacks {
  onState: (state: 'connecting' | 'connected' | 'fallback' | 'disconnected', detail?: string) => void;
  onStats: (stats: StreamStats) => void;
  onClipboard: (text: string) => void;
  onDisplays: (displays: DisplayInfo[]) => void;
}

export class RemoteStreamClient {
  private ws: WebSocket | null = null;
  private pc: RTCPeerConnection | null = null;
  private dc: RTCDataChannel | null = null;
  private audioCtx: AudioContext | null = null;
  private nextAudioTime = 0;
  private audioEnabled = false;
  private transport: TransportKind = 'auto';
  private closed = false;
  private rttTimer: number | null = null;
  private lastRttMs: number | undefined;

  constructor(
    private videoEl: HTMLVideoElement,
    private canvasEl: HTMLCanvasElement,
    private callbacks: RemoteClientCallbacks,
  ) {}

  async connect(mode: TransportKind = 'auto'): Promise<void> {
    this.disconnect();
    this.closed = false;
    this.transport = mode;
    this.callbacks.onState('connecting');

    if (mode === 'ws-mjpeg') {
      this.connectWsFallback();
      return;
    }

    try {
      await this.connectWebRtc();
    } catch (err) {
      if (this.closed) return;
      if (mode === 'auto') {
        console.warn('WebRTC setup failed, falling back to WS MJPEG:', err);
        this.connectWsFallback();
      } else {
        this.callbacks.onState('disconnected', String(err));
      }
    }
  }

  private async connectWebRtc(): Promise<void> {
    const iceRes = await fetch('/api/remote/ice-config', {
      headers: {
        Authorization: `Bearer ${localStorage.getItem('link_session_token') || ''}`,
      },
    }).catch(() => null);
    const iceJson = iceRes && iceRes.ok ? await iceRes.json() : { iceServers: [] };

    const pc = new RTCPeerConnection({
      iceServers: iceJson.iceServers || [],
    });
    this.pc = pc;

    pc.addTransceiver('video', { direction: 'recvonly' });
    const dc = pc.createDataChannel('control', { ordered: true });
    this.dc = dc;

    dc.onopen = () => {
      this.callbacks.onState('connected', 'WebRTC H.264');
      this.startPingLoop();
    };
    dc.onmessage = (ev) => {
      if (typeof ev.data === 'string') {
        this.handleControlJson(ev.data);
      }
    };

    pc.ontrack = (ev) => {
      if (ev.streams && ev.streams[0]) {
        this.videoEl.srcObject = ev.streams[0];
      } else {
        const ms = new MediaStream([ev.track]);
        this.videoEl.srcObject = ms;
      }
      this.videoEl.style.display = 'block';
      this.canvasEl.style.display = 'none';
      this.videoEl.play().catch(() => {});
    };

    pc.oniceconnectionstatechange = () => {
      if (this.closed) return;
      if (
        (pc.iceConnectionState === 'failed' || pc.iceConnectionState === 'disconnected') &&
        this.transport === 'auto'
      ) {
        this.pc?.close();
        this.pc = null;
        this.connectWsFallback();
      }
    };

    const offer = await pc.createOffer();
    await pc.setLocalDescription(offer);

    await waitForIceGathering(pc, 1500);

    const answerRes = await fetch('/api/remote/webrtc/offer', {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Authorization: `Bearer ${localStorage.getItem('link_session_token') || ''}`,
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
    await pc.setRemoteDescription({ type: 'answer', sdp });
  }

  private connectWsFallback(): void {
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const wsUrl = `${proto}//${location.host}${authQueryUrl('/ws/remote')}`;
    const ws = new WebSocket(wsUrl);
    ws.binaryType = 'arraybuffer';
    this.ws = ws;

    this.videoEl.style.display = 'none';
    this.canvasEl.style.display = 'block';

    ws.onopen = () => {
      this.callbacks.onState('fallback', 'WS MJPEG');
      this.startPingLoop();
      if (this.audioEnabled) {
        this.sendControl({ type: 'set_audio', enabled: true });
      }
    };

    ws.onmessage = (ev) => {
      if (typeof ev.data === 'string') {
        this.handleControlJson(ev.data);
      } else if (ev.data instanceof ArrayBuffer) {
        this.handleBinaryFrame(ev.data);
      }
    };

    ws.onclose = () => {
      if (!this.closed) {
        this.callbacks.onState('disconnected');
      }
    };
  }

  private handleControlJson(raw: string): void {
    try {
      const msg = JSON.parse(raw);
      if (msg.type === 'stats') {
        this.callbacks.onStats({
          ...msg,
          rtt_ms: msg.rtt_ms ?? this.lastRttMs,
        });
      } else if (msg.type === 'clipboard_data') {
        this.callbacks.onClipboard(msg.text || '');
      } else if (msg.type === 'displays_updated') {
        this.callbacks.onDisplays(msg.displays || []);
      } else if (msg.type === 'pong' && typeof msg.ts === 'number') {
        this.lastRttMs = Math.max(0, Math.round(performance.now() - msg.ts));
      }
    } catch {
      // ignore malformed messages
    }
  }

  private handleBinaryFrame(buf: ArrayBuffer): void {
    const view = new DataView(buf);
    if (buf.byteLength < 1) return;
    const kind = view.getUint8(0);
    if (kind === 0x01 && buf.byteLength > 13) {
      const jpegSlice = new Uint8Array(buf, 13);
      const blob = new Blob([jpegSlice], { type: 'image/jpeg' });
      createImageBitmap(blob)
        .then((bmp) => {
          if (this.canvasEl.width !== bmp.width || this.canvasEl.height !== bmp.height) {
            this.canvasEl.width = bmp.width;
            this.canvasEl.height = bmp.height;
          }
          const ctx = this.canvasEl.getContext('2d');
          ctx?.drawImage(bmp, 0, 0);
          bmp.close();
        })
        .catch(() => {});
    } else if (kind === 0x02 && buf.byteLength > 6 && this.audioEnabled) {
      const rate = view.getUint32(1, false);
      const channels = view.getUint8(5);
      this.playPcm16(buf.slice(6), rate, channels);
    }
  }

  private playPcm16(pcmBuf: ArrayBuffer, rate: number, channels: number): void {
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
    if (enabled && this.pc && !this.ws) {
      // Also attach WS audio stream when in WebRTC mode so PCM audio plays cleanly.
      this.connectAudioWs();
    }
  }

  private connectAudioWs(): void {
    if (this.ws) return;
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const ws = new WebSocket(`${proto}//${location.host}${authQueryUrl('/ws/remote')}`);
    ws.binaryType = 'arraybuffer';
    this.ws = ws;
    ws.onopen = () => {
      ws.send(JSON.stringify({ type: 'switch_transport', mode: 'web-rtc' }));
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
  }

  sendControl = (msg: { type: string; [key: string]: unknown }): void => {
    const raw = JSON.stringify(msg);
    if (this.dc && this.dc.readyState === 'open') {
      this.dc.send(raw);
    } else if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(raw);
    }
  };

  private startPingLoop(): void {
    if (this.rttTimer !== null) window.clearInterval(this.rttTimer);
    this.rttTimer = window.setInterval(() => {
      this.sendControl({ type: 'ping', ts: Math.round(performance.now()) });
    }, 2000);
  }

  disconnect(): void {
    this.closed = true;
    if (this.rttTimer !== null) {
      window.clearInterval(this.rttTimer);
      this.rttTimer = null;
    }
    if (this.dc) {
      this.dc.close();
      this.dc = null;
    }
    if (this.pc) {
      this.pc.close();
      this.pc = null;
    }
    if (this.ws) {
      this.ws.close();
      this.ws = null;
    }
    if (this.audioCtx) {
      this.audioCtx.close().catch(() => {});
      this.audioCtx = null;
    }
    this.videoEl.srcObject = null;
  }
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
