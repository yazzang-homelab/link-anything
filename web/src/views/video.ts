import { apiFetch, authQueryUrl, formatBytes, formatDuration, HostInfo, VideoItem } from '../api';
import { Lang, t } from '../i18n';

export function mountVideoView(container: HTMLElement, host: HostInfo, lang: Lang): () => void {
  const tr = t(lang);
  if (!host.permissions.allow_files) {
    container.innerHTML = `<div class="card"><p>${tr.filesDisabled}</p></div>`;
    return () => {};
  }

  let resumeInterval: number | null = null;
  let activeVideo: VideoItem | null = null;

  container.innerHTML = `
    <div id="v-player-wrap" style="display:none;margin-bottom:16px"></div>
    <div class="card">
      <div class="row" style="justify-content:space-between;margin-bottom:12px">
        <h2 style="margin:0;font-size:18px">${tr.videoTitle}</h2>
        <button class="btn sm" id="v-refresh">${tr.scanLan}</button>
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
    const dlUrl = authQueryUrl(`/api/files/download?path=${encodeURIComponent(item.path)}`);

    playerWrap.style.display = 'block';
    playerWrap.innerHTML = `
      <div class="card">
        <div class="row" style="justify-content:space-between;margin-bottom:10px">
          <strong>${escapeHtml(item.name)}</strong>
          <button class="btn sm" id="v-close">${tr.close}</button>
        </div>
        ${
          item.resume && item.resume.position_sec > 5
            ? `<div class="row" id="v-resume-bar" style="margin-bottom:10px;padding:8px 12px;border-radius:10px;background:rgba(99,102,241,0.16)">
                <span>${tr.videoResumePrompt} <strong>${formatDuration(item.resume.position_sec)}</strong></span>
                <button class="btn sm primary" id="v-do-resume">${tr.videoResumeBtn}</button>
                <button class="btn sm" id="v-do-restart">${tr.videoRestartBtn}</button>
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
        <div class="row" style="margin-top:10px">
          <button class="btn sm" id="v-back10">-10s</button>
          <button class="btn sm" id="v-fwd10">+10s</button>
          <select id="v-speed" style="width:auto">
            <option value="0.75">0.75x</option>
            <option value="1" selected>1.0x</option>
            <option value="1.25">1.25x</option>
            <option value="1.5">1.5x</option>
            <option value="2">2.0x</option>
          </select>
          <select id="v-sub-sel" style="width:auto">
            <option value="-1">${tr.videoNoSubtitles}</option>
            ${item.subtitles
              .map((sub, i) => `<option value="${i}" ${i === 0 ? 'selected' : ''}>${tr.videoSubtitles}: ${escapeHtml(sub.label)}</option>`)
              .join('')}
          </select>
          <button class="btn sm" id="v-pip">${tr.videoPip}</button>
          ${!item.native_playable && !transmux && item.transmux_available ? `<button class="btn sm primary" id="v-transmux">${tr.videoTransmuxTry}</button>` : ''}
          <a class="btn sm" href="${dlUrl}" download="${escapeHtml(item.name)}" style="text-decoration:none">${tr.download}</a>
        </div>
        ${!item.native_playable ? `<p style="font-size:12px;color:var(--muted);margin:8px 0 0">${tr.videoTransmuxNote}</p>` : ''}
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
      grid.innerHTML = `<p style="color:var(--muted)">${tr.videoEmpty}</p>`;
      return;
    }
    grid.innerHTML = items
      .map(
        (v, idx) => `
        <div class="card video-card" data-vid-idx="${idx}">
          <div style="font-weight:600;margin-bottom:6px;word-break:break-word">🎬 ${escapeHtml(v.name)}</div>
          <div class="row" style="font-size:12px;color:var(--muted)">
            <span class="badge">${escapeHtml(v.extension.toUpperCase())}</span>
            <span>${formatBytes(v.size)}</span>
            ${v.subtitles.length > 0 ? `<span class="badge ok">${tr.videoSubtitles} ${v.subtitles.length}</span>` : ''}
            ${v.resume ? `<span class="badge warn">${formatDuration(v.resume.position_sec)}</span>` : ''}
          </div>
        </div>
      `,
      )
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

function escapeHtml(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c] || c));
}
