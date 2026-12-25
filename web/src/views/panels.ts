import { DisplayInfo, escapeHtml } from '../api';
import type { Translations } from '../i18n';
import { icon, IconName } from '../icons';
import type { StreamStats } from '../rtc';

function panelHead(title: string, name: IconName, closeLabel: string): string {
  return `
    <div class="panel-head">
      <strong>${icon(name, 15)} ${escapeHtml(title)}</strong>
      <button type="button" class="btn sm icon-btn" data-close aria-label="${escapeHtml(closeLabel)}">${icon('x', 14)}</button>
    </div>
  `;
}

function sparkline(values: number[], color: string, maxFloor: number): string {
  const w = 116;
  const h = 30;
  if (values.length < 2) {
    return `<svg width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" aria-hidden="true"><line x1="0" y1="${h - 4}" x2="${w}" y2="${h - 4}" stroke="rgba(255,255,255,0.12)" stroke-width="1.5" stroke-dasharray="3 3"/></svg>`;
  }
  const max = Math.max(maxFloor, ...values);
  const step = w / (values.length - 1);
  const points = values
    .map((v, i) => `${(i * step).toFixed(1)},${(h - 3 - (Math.max(0, v) / max) * (h - 6)).toFixed(1)}`)
    .join(' ');
  return `<svg width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" preserveAspectRatio="none" aria-hidden="true">
    <polygon points="0,${h} ${points} ${w},${h}" fill="${color}" fill-opacity="0.16"/>
    <polyline points="${points}" fill="none" stroke="${color}" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/>
  </svg>`;
}

/** The last values of the stream, for the small curves. */
export class StatsHistory {
  private static readonly LENGTH = 40;
  readonly fps: number[] = [];
  readonly rtt: number[] = [];

  add(stats: StreamStats): void {
    this.push(this.fps, stats.fps);
    const rtt = stats.input_rtt_ms ?? stats.rtt_ms;
    if (rtt != null) this.push(this.rtt, rtt);
  }

  private push(list: number[], value: number): void {
    list.push(value);
    if (list.length > StatsHistory.LENGTH) list.shift();
  }
}

const HARDWARE_ENCODERS = ['nvenc', 'qsv', 'amf', 'vaapi', 'videotoolbox', 'mf'];

export function diagnosticsHtml(
  tr: Translations,
  stats: StreamStats | null,
  history: StatsHistory,
  fallback: { transport: string; encoder: string; capture: string },
): string {
  const ms = (value: number | null | undefined, digits = 0) =>
    value == null ? '-' : `${value.toFixed(digits)} ms`;
  const encoder = stats?.encoder_backend || fallback.encoder;
  const hardware = HARDWARE_ENCODERS.some((name) => encoder.includes(name));
  const rows: Array<[string, string]> = [
    [tr.diagTransport, stats?.transport || fallback.transport],
    [tr.diagCodec, stats?.codec || '-'],
    [tr.diagEncoder, encoder ? `${encoder} (${hardware ? 'HW' : 'SW'})` : '-'],
    [tr.diagCapture, fallback.capture || '-'],
    [
      tr.diagResolution,
      stats ? `${stats.width}×${stats.height} · ${Math.round(stats.fps)} fps` : '-',
    ],
    [tr.diagBitrate, stats ? `${stats.bitrate_kbps} kbps` : '-'],
    [tr.diagRtt, ms(stats?.rtt_ms)],
    [tr.diagInput, ms(stats?.input_rtt_ms)],
    [tr.diagInputHost, ms(stats?.host_exec_ms, 2)],
    [tr.diagEncodeMs, ms(stats?.encode_ms, 1)],
    [tr.diagDecodeMs, ms(stats?.decode_ms, 1)],
    [tr.diagDropped, stats ? String(stats.dropped_frames) : '-'],
  ];
  return `
    ${panelHead(tr.diagnosticsTitle, 'info', tr.close)}
    <div class="sparkline-row">
      <div class="sparkline-box">
        <div class="sparkline-head"><span>${escapeHtml(tr.fpsHistory)}</span><strong>${stats ? Math.round(stats.fps) : '-'}</strong></div>
        ${sparkline(history.fps, '#38bdf8', 60)}
      </div>
      <div class="sparkline-box">
        <div class="sparkline-head"><span>${escapeHtml(tr.rttHistory)}</span><strong>${escapeHtml(stats?.rtt_ms ?? '-')}</strong></div>
        ${sparkline(history.rtt, '#a855f7', 50)}
      </div>
    </div>
    <dl class="diag-grid">
      ${rows.map(([label, value]) => `<dt>${escapeHtml(label)}</dt><dd>${escapeHtml(value)}</dd>`).join('')}
    </dl>
  `;
}

/** The displays of the PC, arranged like on its desk. */
export function monitorMapHtml(
  tr: Translations,
  displays: DisplayInfo[],
  activeId: string,
): string {
  const minX = Math.min(...displays.map((d) => d.x));
  const minY = Math.min(...displays.map((d) => d.y));
  const width = Math.max(1, ...displays.map((d) => d.x + d.width - minX));
  const height = Math.max(1, ...displays.map((d) => d.y + d.height - minY));
  const nodes = displays
    .map((d, i) => {
      const box = [
        `left:${(6 + ((d.x - minX) / width) * 88).toFixed(1)}%`,
        `top:${(10 + ((d.y - minY) / height) * 80).toFixed(1)}%`,
        `width:${Math.max(16, (d.width / width) * 86).toFixed(1)}%`,
        `height:${Math.max(24, (d.height / height) * 76).toFixed(1)}%`,
      ].join(';');
      return `
        <button type="button" class="monitor-map-node ${d.id === activeId ? 'active' : ''}" data-display="${escapeHtml(d.id)}" aria-pressed="${d.id === activeId}" title="${escapeHtml(d.name)}" style="${box}">
          <span>${i + 1}${d.primary ? ' ★' : ''}</span>
          <small>${escapeHtml(d.width)}×${escapeHtml(d.height)}</small>
        </button>
      `;
    })
    .join('');
  return `
    ${panelHead(tr.monitorMap, 'multi-monitor', tr.close)}
    <div class="monitor-map-canvas">${nodes}</div>
  `;
}
