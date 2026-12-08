import { apiFetch, HostInfo, HostPermissions } from '../api';
import { Lang, setLang, t } from '../i18n';

export function mountSettingsView(
  container: HTMLElement,
  host: HostInfo,
  lang: Lang,
  onLangChange: (newLang: Lang) => void,
  onHostChange: (updated: HostInfo) => void,
): () => void {
  const tr = t(lang);
  const currentTheme = localStorage.getItem('link_theme') || 'auto';
  const currentSpeed = localStorage.getItem('link_trackpad_speed') || '1.4';
  const currentQuality = localStorage.getItem('link_default_quality') || 'auto';

  container.innerHTML = `
    <div class="grid-2">
      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${tr.settingsTitle}</h2>
        <div class="field">
          <label>${tr.language}</label>
          <select id="s-lang">
            <option value="ko" ${lang === 'ko' ? 'selected' : ''}>한국어</option>
            <option value="en" ${lang === 'en' ? 'selected' : ''}>English</option>
          </select>
        </div>
        <div class="field">
          <label>${tr.theme}</label>
          <select id="s-theme">
            <option value="auto" ${currentTheme === 'auto' ? 'selected' : ''}>${tr.themeAuto}</option>
            <option value="dark" ${currentTheme === 'dark' ? 'selected' : ''}>${tr.themeDark}</option>
            <option value="light" ${currentTheme === 'light' ? 'selected' : ''}>${tr.themeLight}</option>
          </select>
        </div>
        <div class="field">
          <label>${tr.trackpadSpeed}: <span id="s-speed-val">${currentSpeed}</span>x</label>
          <input type="range" id="s-speed" min="0.5" max="3.0" step="0.1" value="${currentSpeed}">
        </div>
        <div class="field">
          <label>${tr.defaultQuality}</label>
          <select id="s-quality">
            <option value="auto" ${currentQuality === 'auto' ? 'selected' : ''}>${tr.qualityAuto}</option>
            <option value="crisp" ${currentQuality === 'crisp' ? 'selected' : ''}>${tr.qualityCrisp}</option>
            <option value="balanced" ${currentQuality === 'balanced' ? 'selected' : ''}>${tr.qualityBalanced}</option>
            <option value="low" ${currentQuality === 'low' ? 'selected' : ''}>${tr.qualityLow}</option>
          </select>
        </div>
      </div>

      <div class="card">
        <h2 style="margin-top:0;font-size:18px">${tr.hostPermissions}</h2>
        <div class="field"><label><input type="checkbox" id="p-remote" ${host.permissions.allow_remote ? 'checked' : ''}> ${tr.permRemote}</label></div>
        <div class="field"><label><input type="checkbox" id="p-files" ${host.permissions.allow_files ? 'checked' : ''}> ${tr.permFiles}</label></div>
        <div class="field"><label><input type="checkbox" id="p-write" ${host.permissions.allow_file_write ? 'checked' : ''}> ${tr.permWrite}</label></div>
        <div class="field"><label><input type="checkbox" id="p-clip" ${host.permissions.allow_clipboard ? 'checked' : ''}> ${tr.permClipboard}</label></div>
        <div class="field"><label><input type="checkbox" id="p-audio" ${host.permissions.allow_audio ? 'checked' : ''}> ${tr.permAudio}</label></div>
        <div id="p-status" style="font-size:12px;color:var(--ok)"></div>
      </div>
    </div>
  `;

  (container.querySelector('#s-lang') as HTMLSelectElement).onchange = (e) => {
    const val = (e.target as HTMLSelectElement).value as Lang;
    setLang(val);
    onLangChange(val);
  };

  (container.querySelector('#s-theme') as HTMLSelectElement).onchange = (e) => {
    const val = (e.target as HTMLSelectElement).value;
    localStorage.setItem('link_theme', val);
    document.documentElement.setAttribute('data-theme', val);
  };

  const speedEl = container.querySelector('#s-speed') as HTMLInputElement;
  const speedVal = container.querySelector('#s-speed-val') as HTMLElement;
  speedEl.oninput = () => {
    speedVal.textContent = speedEl.value;
    localStorage.setItem('link_trackpad_speed', speedEl.value);
  };

  (container.querySelector('#s-quality') as HTMLSelectElement).onchange = (e) => {
    localStorage.setItem('link_default_quality', (e.target as HTMLSelectElement).value);
  };

  const permIds = ['p-remote', 'p-files', 'p-write', 'p-clip', 'p-audio'];
  const permStatus = container.querySelector('#p-status') as HTMLElement;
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
    permStatus.textContent = tr.saved;
    window.setTimeout(() => {
      permStatus.textContent = '';
    }, 1800);
  };

  permIds.forEach((id) => {
    (container.querySelector(`#${id}`) as HTMLInputElement).onchange = savePermissions;
  });

  return () => {};
}
