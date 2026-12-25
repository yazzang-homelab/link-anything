import {
  apiFetch,
  authQueryUrl,
  escapeHtml,
  formatBytes,
  formatDuration,
  HostInfo,
  ResumeState,
  VideoItem,
} from '../api';
import { onBack } from '../back';
import { describeError } from '../errors';
import { fill, Lang, t, Translations } from '../i18n';
import { icon } from '../icons';

const SAVE_POSITION_MS = 5000;
const SKIP_SEC = 10;
const SPEEDS = [0.75, 1, 1.25, 1.5, 2];

/** Where to go on, unless the video has only just begun or is over. */
function resumePosition(resume: ResumeState | undefined): number | null {
  if (!resume || resume.position_sec <= 5) return null;
  if (resume.duration_sec && resume.position_sec > resume.duration_sec - 10) return null;
  return resume.position_sec;
}

function cardHtml(tr: Translations, item: VideoItem, index: number): string {
  const position = resumePosition(item.resume);
  const total = item.resume?.duration_sec;
  return `
    <button type="button" class="card video-card" data-video="${index}" aria-label="${escapeHtml(fill(tr.videoPlay, { name: item.name }))}">
      <span class="video-poster">
        <span class="video-poster-pills">
          <span class="badge">${escapeHtml(item.extension.toUpperCase())}</span>
          ${item.subtitles.length > 0 ? `<span class="badge">${escapeHtml(tr.videoSubtitles)} ${item.subtitles.length}</span>` : ''}
        </span>
        <span class="video-play-badge">${icon('play', 20)}</span>
        ${position !== null && total ? `<span class="resume-progress"><span class="resume-progress-fill" style="width:${Math.round((position / total) * 100)}%"></span></span>` : ''}
      </span>
      <span class="video-card-body">
        <strong>${escapeHtml(item.name)}</strong>
        <small>${formatBytes(item.size)}${position !== null ? ` · ${escapeHtml(fill(tr.videoResumePrompt, { time: formatDuration(position) }))}` : ''}</small>
      </span>
    </button>
  `;
}

function playerHtml(tr: Translations, item: VideoItem, converted: boolean, position: number | null): string {
  const e = escapeHtml;
  const pathQuery = `path=${encodeURIComponent(item.path)}`;
  const source = authQueryUrl(`/api/video/stream?${pathQuery}${converted ? '&transmux=1' : ''}`);
  const file = authQueryUrl(`/api/files/download?${pathQuery}&download=1`);
  const convertible = item.transmux_available && !converted;
  const convertButton = `<button type="button" class="btn primary" data-convert>${icon('play', 14)} ${e(tr.videoConvert)}</button>`;
  return `
    <div class="card">
      <div class="card-title-row">
        <h2 class="card-title">${icon('play', 16)} <span>${e(item.name)}</span></h2>
        <button type="button" class="btn icon-btn" id="v-close" aria-label="${e(tr.close)}">${icon('x', 15)}</button>
      </div>
      ${
        position !== null
          ? `<div class="video-notice" id="v-resume">
              <span>${e(fill(tr.videoResumePrompt, { time: formatDuration(position) }))}</span>
              <button type="button" class="btn primary" id="v-resume-yes">${icon('play', 14)} ${e(tr.videoResumeBtn)}</button>
              <button type="button" class="btn" id="v-resume-no">${e(tr.videoRestartBtn)}</button>
            </div>`
          : ''
      }
      <div class="video-notice warn" id="v-problem" role="alert" hidden>
        <span>${e(converted ? tr.videoConvertFailed : tr.videoCantPlay)}</span>
        ${convertible ? convertButton : ''}
      </div>
      <video class="cinema-player" id="v-video" src="${e(source)}" controls playsinline>
        ${item.subtitles
          .map(
            (sub, i) =>
              `<track kind="subtitles" label="${e(sub.label)}" srclang="${e(sub.lang)}" src="${e(authQueryUrl(`/api/video/subtitle?path=${encodeURIComponent(sub.path)}`))}" ${i === 0 ? 'default' : ''}>`,
          )
          .join('')}
      </video>
      <div class="video-controls">
        <button type="button" class="btn" data-skip="${-SKIP_SEC}">−${SKIP_SEC} s</button>
        <button type="button" class="btn" data-skip="${SKIP_SEC}">+${SKIP_SEC} s</button>
        <select id="v-speed" aria-label="${e(tr.videoSpeed)}">
          ${SPEEDS.map((speed) => `<option value="${speed}" ${speed === 1 ? 'selected' : ''}>${speed}×</option>`).join('')}
        </select>
        ${
          item.subtitles.length > 0
            ? `<select id="v-subtitles" aria-label="${e(tr.videoSubtitles)}">
                ${item.subtitles.map((sub, i) => `<option value="${i}">${e(tr.videoSubtitles)}: ${e(sub.label)}</option>`).join('')}
                <option value="-1">${e(tr.videoNoSubtitles)}</option>
              </select>`
            : ''
        }
        ${document.pictureInPictureEnabled ? `<button type="button" class="btn" id="v-pip">${icon('pip', 15)} ${e(tr.videoPip)}</button>` : ''}
        <a class="btn" href="${e(file)}" download="${e(item.name)}">${icon('download', 15)} ${e(tr.download)}</a>
      </div>
    </div>
  `;
}

export function mountVideoView(container: HTMLElement, host: HostInfo, lang: Lang): () => void {
  const tr = t(lang);
  if (!host.permissions.allow_files) {
    container.innerHTML = `<div class="empty-state">${icon('video', 30)}<p>${escapeHtml(tr.filesDisabled)}</p></div>`;
    return () => {};
  }

  container.innerHTML = `
    <div class="video-player" id="v-player" hidden></div>
    <div class="card">
      <div class="card-title-row">
        <h2 class="card-title">${icon('video', 18)} ${escapeHtml(tr.videoTitle)}</h2>
        <button type="button" class="btn icon-btn" id="v-refresh" title="${escapeHtml(tr.scanLan)}" aria-label="${escapeHtml(tr.scanLan)}">${icon('refresh', 15)}</button>
      </div>
      <div id="v-grid" class="video-grid"></div>
    </div>
  `;
  const player = container.querySelector<HTMLElement>('#v-player')!;
  const grid = container.querySelector<HTMLElement>('#v-grid')!;

  let items: VideoItem[] = [];
  let playing: { item: VideoItem; video: HTMLVideoElement; timer: number } | null = null;
  let disposed = false;

  /** Remembers the position on the PC, so that any device can go on from there. */
  const savePosition = async () => {
    if (!playing) return;
    const { item, video } = playing;
    if (video.currentTime < 1) return;
    await apiFetch('/api/video/resume', {
      method: 'PUT',
      body: JSON.stringify({
        path: item.path,
        position_sec: video.currentTime,
        duration_sec: Number.isFinite(video.duration) ? video.duration : null,
      }),
    }).catch(() => {});
  };

  const stop = async () => {
    if (!playing) return;
    window.clearInterval(playing.timer);
    playing.video.onpause = null;
    playing.video.onerror = null;
    const saved = savePosition();
    playing.video.pause();
    playing = null;
    player.hidden = true;
    player.innerHTML = '';
    await saved;
  };

  const play = (item: VideoItem, converted = false) => {
    void stop();
    // A video that is converted on the way cannot start in the middle.
    const position = converted ? null : resumePosition(item.resume);
    player.innerHTML = playerHtml(tr, item, converted, position);
    player.hidden = false;
    const video = player.querySelector('video')!;
    playing = { item, video, timer: window.setInterval(() => !video.paused && void savePosition(), SAVE_POSITION_MS) };

    const start = () => void video.play().catch(() => {});
    const showProblem = () => {
      player.querySelector<HTMLElement>('#v-problem')!.hidden = false;
      player.querySelector('#v-resume')?.remove();
    };
    video.onerror = showProblem;
    // Sound without a picture: the browser does not know this kind of video.
    video.onloadedmetadata = () => video.videoWidth === 0 && showProblem();
    video.onpause = () => void savePosition();

    player.querySelector<HTMLElement>('#v-close')!.onclick = closePlayer;
    player.querySelector<HTMLElement>('[data-convert]')?.addEventListener('click', () => play(item, true));
    player.querySelectorAll<HTMLElement>('[data-skip]').forEach((button) => {
      button.onclick = () => (video.currentTime = Math.max(0, video.currentTime + Number(button.dataset.skip)));
    });
    player.querySelector<HTMLSelectElement>('#v-speed')!.onchange = (e) => {
      video.playbackRate = Number((e.target as HTMLSelectElement).value);
    };
    player.querySelector('#v-subtitles')?.addEventListener('change', (e) => {
      const index = Number((e.target as HTMLSelectElement).value);
      Array.from(video.textTracks).forEach((track, i) => (track.mode = i === index ? 'showing' : 'disabled'));
    });
    player.querySelector('#v-pip')?.addEventListener('click', () => {
      const change = document.pictureInPictureElement ? document.exitPictureInPicture() : video.requestPictureInPicture();
      change.catch(() => {});
    });

    if (position === null) {
      start();
    } else {
      const resumeBar = player.querySelector<HTMLElement>('#v-resume')!;
      const startAt = (seconds: number) => {
        resumeBar.hidden = true;
        video.currentTime = seconds;
        start();
      };
      player.querySelector<HTMLElement>('#v-resume-yes')!.onclick = () => startAt(position);
      player.querySelector<HTMLElement>('#v-resume-no')!.onclick = () => startAt(0);
      video.onplay = () => (resumeBar.hidden = true);
    }
    const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
    player.scrollIntoView({ block: 'start', behavior: calm ? 'auto' : 'smooth' });
    video.focus({ preventScroll: true });
  };

  const closePlayer = async () => {
    await stop();
    void loadLibrary();
  };
  const forgetBack = onBack(() => {
    if (!playing) return false;
    void closePlayer();
    return true;
  });

  const showNote = (html: string) => (grid.innerHTML = `<div class="empty-state">${html}</div>`);
  const loadLibrary = async () => {
    if (items.length === 0) showNote(`<p>${escapeHtml(tr.loading)}</p>`);
    try {
      const list = await apiFetch<VideoItem[]>('/api/video/library');
      if (disposed) return;
      items = list;
    } catch (err) {
      if (disposed) return;
      items = [];
      showNote(`
        <strong>${escapeHtml(tr.videoLoadFailed)}</strong>
        <p>${escapeHtml(describeError(tr, err))}</p>
        <button type="button" class="btn primary">${icon('refresh', 15)} ${escapeHtml(tr.retry)}</button>
      `);
      grid.querySelector('button')!.onclick = () => void loadLibrary();
      return;
    }
    if (items.length === 0) {
      showNote(`${icon('video', 30)}<p>${escapeHtml(tr.videoEmpty)}</p>`);
      return;
    }
    grid.innerHTML = items.map((item, i) => cardHtml(tr, item, i)).join('');
    grid.querySelectorAll<HTMLElement>('[data-video]').forEach((card) => {
      card.onclick = () => play(items[Number(card.dataset.video)]);
    });
  };

  container.querySelector<HTMLElement>('#v-refresh')!.onclick = () => void loadLibrary();
  void loadLibrary();

  return () => {
    disposed = true;
    forgetBack();
    void stop();
  };
}
