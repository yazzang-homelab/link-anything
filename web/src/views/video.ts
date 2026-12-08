import {
  apiFetch,
  authQueryUrl,
  escapeHtml,
  formatBytes,
  formatDuration,
  HostInfo,
  VideoItem,
} from '../api';
import { Lang, t } from '../i18n';
import { icon } from '../icons';

export function mountVideoView(container: HTMLElement, host: HostInfo, lang: Lang): () => void {
  const tr = t(lang);
  if (!host.permissions.allow_files) {
    container.innerHTML = `<div class="card"><p>${escapeHtml(tr.filesDisabled)}</p></div>`;
    return () => {};
  }

  let resumeInterval: number | null = null;
  let activeVideo: VideoItem | null = null;

  container.innerHTML = `
    <div id="v-player-wrap" style="display:none;margin-bottom:16px"></div>
    <div class="card">
      <div class="card-title-row">
        <h2 class="card-title">${icon('video', 18)} ${escapeHtml(tr.videoTitle)}</h2>
        <button type="button" class="btn sm" id="v-refresh">${icon('refresh', 13)} ${escapeHtml(tr.scanLan)}</button>
      </div>
      <div id="v-grid" class="video-grid"></div>
    </div>
  `;

  const playerWrap = container.querySelector('#v-player-wrap') as HTMLElement;
  const grid = container.querySelector('#v-grid') as HTMLElement;

  const saveResume = async (vid: VideoItem, pos: number, dur: number) => {
    if (!Number.isFinite(pos) || pos < 1) return;
    await apiFetch('/api/video/resume', {
      method: 'PUT',
      body: JSON.stringify({
        path: vid.path,
        position_sec: pos,
        duration_sec: Number.isFinite(dur) ? dur : null,
      }),
    }).catch(() => {});
  };

  const stopPlayer = () => {
    if (resumeInterval !== null) {
      window.clearInterval(resumeInterval);
      resumeInterval = null;
    }
    const vidEl = playerWrap.querySelector('video') as HTMLVideoElement | null;
    if (vidEl && activeVideo) {
      saveResume(activeVideo, vidEl.currentTime, vidEl.duration);
    }
    playerWrap.style.display = 'none';
    playerWrap.innerHTML = '';
    activeVideo = null;
  };

  const playVideo = (item: VideoItem, transmux = false) => {
    stopPlayer();
    activeVideo = item;
    const streamUrl = authQueryUrl(
      `/api/video/stream?path=${encodeURIComponent(item.path)}${transmux ? '&transmux=1' : ''}`,
    );
    const dlUrl = authQueryUrl(
      `/api/files/download?path=${encodeURIComponent(item.path)}&download=1`,
    );

    playerWrap.style.display = 'block';
    playerWrap.innerHTML = `
      <div class="card">
        <div class="card-title-row" style="margin-bottom:12px">
          <strong style="display:inline-flex;align-items:center;gap:8px;word-break:break-word">${icon('play', 16)} ${escapeHtml(item.name)}</strong>
          <button type="button" class="btn sm icon-btn" id="v-close" title="${escapeHtml(tr.close)}" aria-label="${escapeHtml(tr.close)}">${icon('x', 15)}</button>
        </div>
        ${
          item.resume && item.resume.position_sec > 5
            ? `<div class="row" id="v-resume-bar" style="margin-bottom:12px;padding:10px 14px;border-radius:10px;background:rgba(99,102,241,0.14);border:1px solid rgba(99,102,241,0.28)">
                <span style="font-size:13px">${escapeHtml(tr.videoResumePrompt)} <strong>${formatDuration(item.resume.position_sec)}</strong></span>
                <button type="button" class="btn sm primary" id="v-do-resume">${icon('play', 13)} ${escapeHtml(tr.videoResumeBtn)}</button>
                <button type="button" class="btn sm" id="v-do-restart">${escapeHtml(tr.videoRestartBtn)}</button>
              </div>`
            : ''
        }
        <video class="cinema-player" id="v-video" controls playsinline crossorigin="anonymous">
          <source src="${streamUrl}" type="${transmux ? 'video/mp4' : guessMime(item.extension)}">
          ${item.subtitles
            .map(
              (sub, idx) =>
                `<track kind="subtitles" label="${escapeHtml(sub.label)}" srclang="${escapeHtml(sub.lang)}" src="${authQueryUrl(`/api/video/subtitle?path=${encodeURIComponent(sub.path)}`)}" ${idx === 0 ? 'default' : ''}>`,
            )
            .join('')}
        </video>
        <div class="row" style="margin-top:12px">
          <button type="button" class="btn sm" id="v-back10">-10s</button>
          <button type="button" class="btn sm" id="v-fwd10">+10s</button>
          <select id="v-speed" style="width:auto">
            <option value="0.75">0.75x</option>
            <option value="1" selected>1.0x</option>
            <option value="1.25">1.25x</option>
            <option value="1.5">1.5x</option>
            <option value="2">2.0x</option>
          </select>
          <select id="v-sub-sel" style="width:auto">
            <option value="-1">${escapeHtml(tr.videoNoSubtitles)}</option>
            ${item.subtitles
              .map((sub, i) => `<option value="${i}" ${i === 0 ? 'selected' : ''}>${escapeHtml(tr.videoSubtitles)}: ${escapeHtml(sub.label)}</option>`)
              .join('')}
          </select>
          <button type="button" class="btn sm" id="v-pip">${icon('pip', 14)} ${escapeHtml(tr.videoPip)}</button>
          ${!item.native_playable && !transmux && item.transmux_available ? `<button type="button" class="btn sm primary" id="v-transmux">${icon('play', 13)} ${escapeHtml(tr.videoTransmuxTry)}</button>` : ''}
          <a class="btn sm" href="${escapeHtml(dlUrl)}" download="${escapeHtml(item.name)}" style="text-decoration:none">${icon('download', 13)} ${escapeHtml(tr.download)}</a>
        </div>
        ${!item.native_playable ? `<p style="font-size:12px;color:var(--muted);margin:10px 0 0">${escapeHtml(tr.videoTransmuxNote)}</p>` : ''}
      </div>
    `;

    const videoEl = playerWrap.querySelector('#v-video') as HTMLVideoElement;
    (playerWrap.querySelector('#v-close') as HTMLButtonElement).onclick = () => stopPlayer();
    (playerWrap.querySelector('#v-back10') as HTMLButtonElement).onclick = () => {
      videoEl.currentTime = Math.max(0, videoEl.currentTime - 10);
    };
    (playerWrap.querySelector('#v-fwd10') as HTMLButtonElement).onclick = () => {
      videoEl.currentTime += 10;
    };
    (playerWrap.querySelector('#v-speed') as HTMLSelectElement).onchange = (e) => {
      videoEl.playbackRate = Number((e.target as HTMLSelectElement).value);
    };
    (playerWrap.querySelector('#v-sub-sel') as HTMLSelectElement).onchange = (e) => {
      const idx = Number((e.target as HTMLSelectElement).value);
      for (let i = 0; i < videoEl.textTracks.length; i++) {
        videoEl.textTracks[i].mode = i === idx ? 'showing' : 'disabled';
      }
    };
    (playerWrap.querySelector('#v-pip') as HTMLButtonElement).onclick = () => {
      if (document.pictureInPictureElement) {
        document.exitPictureInPicture().catch(() => {});
      } else {
        videoEl.requestPictureInPicture?.().catch(() => {});
      }
    };

    const txBtn = playerWrap.querySelector('#v-transmux') as HTMLButtonElement | null;
    if (txBtn) txBtn.onclick = () => playVideo(item, true);

    const resumeBtn = playerWrap.querySelector('#v-do-resume') as HTMLButtonElement | null;
    const restartBtn = playerWrap.querySelector('#v-do-restart') as HTMLButtonElement | null;
    if (resumeBtn && item.resume) {
      const targetPos = item.resume.position_sec;
      resumeBtn.onclick = () => {
        videoEl.currentTime = targetPos;
        videoEl.play().catch(() => {});
        playerWrap.querySelector('#v-resume-bar')?.remove();
      };
    }
    if (restartBtn) {
      restartBtn.onclick = () => {
        videoEl.currentTime = 0;
        videoEl.play().catch(() => {});
        playerWrap.querySelector('#v-resume-bar')?.remove();
      };
    }

    videoEl.onpause = () => saveResume(item, videoEl.currentTime, videoEl.duration);
    resumeInterval = window.setInterval(() => {
      if (!videoEl.paused) {
        saveResume(item, videoEl.currentTime, videoEl.duration);
      }
    }, 5000);
  };

  const loadLibrary = async () => {
    const items = await apiFetch<VideoItem[]>('/api/video/library').catch(() => []);
    if (items.length === 0) {
      grid.innerHTML = `<p style="color:var(--muted)">${escapeHtml(tr.videoEmpty)}</p>`;
      return;
    }
    grid.innerHTML = items
      .map((v, idx) => {
        const resumePct =
          v.resume && v.resume.duration_sec && v.resume.duration_sec > 0
            ? Math.min(100, Math.max(2, Math.round((v.resume.position_sec / v.resume.duration_sec) * 100)))
            : v.resume && v.resume.position_sec > 5
              ? 35
              : 0;
        return `
          <div class="card video-card" data-vid-idx="${idx}">
            <div class="video-poster">
              <div class="video-poster-pills">
                <span class="badge">${escapeHtml(v.extension.toUpperCase())}</span>
                ${v.subtitles.length > 0 ? `<span class="badge ok">${escapeHtml(tr.videoSubtitles)} ${v.subtitles.length}</span>` : ''}
              </div>
              <div class="video-play-badge">${icon('play', 20)}</div>
              ${resumePct > 0 ? `<div class="resume-progress"><div class="resume-progress-fill" style="width:${resumePct}%"></div></div>` : ''}
            </div>
            <div class="video-card-body">
              <div style="font-weight:600;font-size:13.5px;margin-bottom:6px;word-break:break-word;line-height:1.35">${escapeHtml(v.name)}</div>
              <div class="row" style="font-size:12px;color:var(--muted);justify-content:space-between">
                <span>${formatBytes(v.size)}</span>
                ${v.resume ? `<span class="badge warn">${formatDuration(v.resume.position_sec)}</span>` : ''}
              </div>
            </div>
          </div>
        `;
      })
      .join('');

    grid.querySelectorAll<HTMLElement>('[data-vid-idx]').forEach((card) => {
      card.onclick = () => {
        const idx = Number(card.dataset.vidIdx);
        if (items[idx]) playVideo(items[idx]);
      };
    });
  };

  (container.querySelector('#v-refresh') as HTMLButtonElement).onclick = () => loadLibrary();
  loadLibrary();

  return () => stopPlayer();
}

function guessMime(ext: string): string {
  switch (ext.toLowerCase()) {
    case 'mp4':
    case 'm4v':
      return 'video/mp4';
    case 'mov':
      return 'video/quicktime';
    case 'webm':
      return 'video/webm';
    case 'mkv':
      return 'video/x-matroska';
    case 'avi':
      return 'video/x-msvideo';
    default:
      return 'video/mp4';
  }
}
