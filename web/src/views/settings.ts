import { apiFetch, escapeHtml, HostInfo, HostPermissions } from '../api';
import { Lang, setLang, t } from '../i18n';
import { icon } from '../icons';
import { showToast } from '../toast';

export function mountSettingsView(
  container: HTMLElement,
  host: HostInfo,
  lang: Lang,
  onLangChange: (newLang: Lang) => void,
  onHostChange: (updated: HostInfo) => void,
): () => void {
  const tr = t(lang);
  let currentTheme = localStorage.getItem('link_theme') || 'auto';
  const currentSpeed = localStorage.getItem('link_trackpad_speed') || '1.4';
  const currentQuality = localStorage.getItem('link_default_quality') || 'auto';

  const permRow = (id: string, title: string, desc: string, checked: boolean) => `
    <div class="toggle-row">
      <div class="toggle-meta">
        <span class="toggle-title">${escapeHtml(title)}</span>
        <span class="toggle-desc">${escapeHtml(desc)}</span>
      </div>
      <label class="toggle-switch">
        <input type="checkbox" id="${id}" ${checked ? 'checked' : ''}>
        <span class="toggle-slider"></span>
      </label>
    </div>
  `;

  container.innerHTML = `
    <div class="grid-2">
      <div class="card">
        <div class="card-title-row">
          <h2 class="card-title">${icon('settings', 18)} ${escapeHtml(tr.settingsTitle)}</h2>
        </div>
        <div class="field">
          <label for="s-lang">${icon('globe', 13)} ${escapeHtml(tr.language)}</label>
          <select id="s-lang">
            <option value="ko" ${lang === 'ko' ? 'selected' : ''}>한국어</option>
            <option value="en" ${lang === 'en' ? 'selected' : ''}>English</option>
            <option value="zh" ${lang === 'zh' ? 'selected' : ''}>简体中文</option>
          </select>
        </div>
        <div class="field">
          <label>${escapeHtml(tr.theme)}</label>
          <div class="theme-cards" id="s-theme-cards">
            <button type="button" class="theme-card ${currentTheme === 'auto' ? 'active' : ''}" data-theme-opt="auto">
              <span class="theme-card-title">${icon('monitor', 14)} ${escapeHtml(tr.themeAuto)}</span>
              <span class="theme-card-desc">${escapeHtml(tr.themeAutoDesc)}</span>
            </button>
            <button type="button" class="theme-card ${currentTheme === 'dark' ? 'active' : ''}" data-theme-opt="dark">
              <span class="theme-card-title">${icon('moon', 14)} ${escapeHtml(tr.themeDark)}</span>
              <span class="theme-card-desc">${escapeHtml(tr.themeDarkDesc)}</span>
            </button>
            <button type="button" class="theme-card ${currentTheme === 'light' ? 'active' : ''}" data-theme-opt="light">
              <span class="theme-card-title">${icon('sun', 14)} ${escapeHtml(tr.themeLight)}</span>
              <span class="theme-card-desc">${escapeHtml(tr.themeLightDesc)}</span>
            </button>
          </div>
        </div>
        <div class="field">
          <label for="s-speed">${escapeHtml(tr.trackpadSpeed)}: <strong id="s-speed-val">${escapeHtml(currentSpeed)}</strong>x</label>
          <input type="range" id="s-speed" min="0.5" max="3.0" step="0.1" value="${escapeHtml(currentSpeed)}">
        </div>
        <div class="field" style="margin-bottom:0">
          <label for="s-quality">${escapeHtml(tr.defaultQuality)}</label>
          <select id="s-quality">
            <option value="auto" ${currentQuality === 'auto' ? 'selected' : ''}>${escapeHtml(tr.qualityAuto)}</option>
            <option value="crisp" ${currentQuality === 'crisp' ? 'selected' : ''}>${escapeHtml(tr.qualityCrisp)}</option>
            <option value="balanced" ${currentQuality === 'balanced' ? 'selected' : ''}>${escapeHtml(tr.qualityBalanced)}</option>
            <option value="low" ${currentQuality === 'low' ? 'selected' : ''}>${escapeHtml(tr.qualityLow)}</option>
          </select>
        </div>
      </div>

      <div class="card">
        <div class="card-title-row">
          <h2 class="card-title">${icon('shield', 18)} ${escapeHtml(tr.hostPermissions)}</h2>
        </div>
        <div>
          ${permRow('p-remote', tr.permRemote, tr.permRemoteDesc, host.permissions.allow_remote)}
          ${permRow('p-files', tr.permFiles, tr.permFilesDesc, host.permissions.allow_files)}
          ${permRow('p-write', tr.permWrite, tr.permWriteDesc, host.permissions.allow_file_write)}
          ${permRow('p-clip', tr.permClipboard, tr.permClipboardDesc, host.permissions.allow_clipboard)}
          ${permRow('p-audio', tr.permAudio, tr.permAudioDesc, host.permissions.allow_audio)}
        </div>
      </div>
    </div>
  `;

  (container.querySelector('#s-lang') as HTMLSelectElement).onchange = (e) => {
    const val = (e.target as HTMLSelectElement).value as Lang;
    setLang(val);
    onLangChange(val);
  };

  const themeCards = container.querySelector('#s-theme-cards') as HTMLElement;
  themeCards.querySelectorAll<HTMLButtonElement>('[data-theme-opt]').forEach((btn) => {
    btn.onclick = () => {
      const val = btn.dataset.themeOpt || 'auto';
      currentTheme = val;
      localStorage.setItem('link_theme', val);
      document.documentElement.setAttribute('data-theme', val);
      themeCards.querySelectorAll<HTMLButtonElement>('[data-theme-opt]').forEach((b) => {
        b.classList.toggle('active', b.dataset.themeOpt === val);
      });
      showToast(tr.saved, 'success');
    };
  });

  const speedEl = container.querySelector('#s-speed') as HTMLInputElement;
  const speedVal = container.querySelector('#s-speed-val') as HTMLElement;
  speedEl.oninput = () => {
    speedVal.textContent = speedEl.value;
    localStorage.setItem('link_trackpad_speed', speedEl.value);
  };

  (container.querySelector('#s-quality') as HTMLSelectElement).onchange = (e) => {
    localStorage.setItem('link_default_quality', (e.target as HTMLSelectElement).value);
    showToast(tr.saved, 'success');
  };

  const permIds = ['p-remote', 'p-files', 'p-write', 'p-clip', 'p-audio'];
  const savePermissions = async () => {
    const next: HostPermissions = {
      allow_remote: (container.querySelector('#p-remote') as HTMLInputElement).checked,
      allow_files: (container.querySelector('#p-files') as HTMLInputElement).checked,
      allow_file_write: (container.querySelector('#p-write') as HTMLInputElement).checked,
      allow_clipboard: (container.querySelector('#p-clip') as HTMLInputElement).checked,
      allow_audio: (container.querySelector('#p-audio') as HTMLInputElement).checked,
    };
    const updated = await apiFetch<HostPermissions>('/api/settings/permissions', {
      method: 'PUT',
      body: JSON.stringify(next),
    });
    onHostChange({ ...host, permissions: updated });
    showToast(tr.saved, 'success');
  };

  permIds.forEach((id) => {
    (container.querySelector(`#${id}`) as HTMLInputElement).onchange = savePermissions;
  });

  return () => {};
}
