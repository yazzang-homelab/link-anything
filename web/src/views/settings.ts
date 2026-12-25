import { apiFetch, escapeHtml, HostInfo, HostPermissions } from '../api';
import { describeError } from '../errors';
import { Lang, t } from '../i18n';
import { icon, IconName } from '../icons';
import { openConfirmDialog } from '../modal';
import { applyTheme, savedTheme, Theme } from '../theme';
import { showToast } from '../toast';

type Permission = keyof HostPermissions;

const LANGUAGES: Array<[Lang, string]> = [
  ['ko', '한국어'],
  ['en', 'English'],
  ['zh', '简体中文'],
];

export function mountSettingsView(
  container: HTMLElement,
  host: HostInfo,
  lang: Lang,
  onLangChange: (newLang: Lang) => void,
  onHostChange: (updated: HostInfo) => void,
): () => void {
  const tr = t(lang);
  const e = escapeHtml;
  let permissions = host.permissions;
  /** The host only takes these settings from devices that may control it. */
  const readOnly = () => host.view_only === true || !permissions.allow_remote;

  const themes: Array<[Theme, IconName, string, string]> = [
    ['auto', 'monitor', tr.themeAuto, tr.themeAutoDesc],
    ['dark', 'moon', tr.themeDark, tr.themeDarkDesc],
    ['light', 'sun', tr.themeLight, tr.themeLightDesc],
  ];
  const qualities = [
    ['auto', tr.qualityAuto],
    ['crisp', tr.qualityCrisp],
    ['balanced', tr.qualityBalanced],
    ['low', tr.qualityLow],
  ];
  const toggles: Array<[Permission, string, string]> = [
    ['allow_remote', tr.permRemote, tr.permRemoteDesc],
    ['allow_files', tr.permFiles, tr.permFilesDesc],
    ['allow_file_write', tr.permWrite, tr.permWriteDesc],
    ['allow_clipboard', tr.permClipboard, tr.permClipboardDesc],
    ['allow_audio', tr.permAudio, tr.permAudioDesc],
  ];
  const speed = localStorage.getItem('link_trackpad_speed') || '1.4';

  container.innerHTML = `
    <div class="grid-2">
      <div class="card">
        <h2 class="card-title">${icon('settings', 18)} ${e(tr.settingsDevice)}</h2>
        <div class="field">
          <label for="s-lang">${e(tr.language)}</label>
          <select id="s-lang">${LANGUAGES.map(([id, name]) => `<option value="${id}">${name}</option>`).join('')}</select>
        </div>
        <div class="field">
          <span class="field-label" id="s-theme-label">${e(tr.theme)}</span>
          <div class="theme-cards" role="group" aria-labelledby="s-theme-label">
            ${themes
              .map(
                ([id, name, title, desc]) => `
                  <button type="button" class="theme-card" data-theme-choice="${id}">
                    <span class="theme-card-title">${icon(name, 15)} ${e(title)}</span>
                    <span class="theme-card-desc">${e(desc)}</span>
                  </button>`,
              )
              .join('')}
          </div>
        </div>
        <div class="field">
          <label for="s-speed">${e(tr.trackpadSpeed)}: <strong id="s-speed-val">${e(speed)}</strong>×</label>
          <input type="range" id="s-speed" min="0.5" max="3.0" step="0.1" value="${e(speed)}">
        </div>
        <div class="field">
          <label for="s-quality">${e(tr.defaultQuality)}</label>
          <select id="s-quality">${qualities.map(([id, name]) => `<option value="${id}">${e(name)}</option>`).join('')}</select>
        </div>
      </div>

      <div class="card">
        <h2 class="card-title">${icon('shield', 18)} ${e(tr.hostPermissions)}</h2>
        <p class="card-note" id="s-readonly" hidden>${icon('lock', 15)} ${e(tr.permissionsReadOnly)}</p>
        ${toggles
          .map(
            ([id, title, desc]) => `
              <label class="toggle-row">
                <span class="toggle-meta">
                  <span class="toggle-title">${e(title)}</span>
                  <span class="toggle-desc">${e(desc)}</span>
                </span>
                <span class="toggle-switch">
                  <input type="checkbox" role="switch" data-permission="${id}">
                  <span class="toggle-slider"></span>
                </span>
              </label>`,
          )
          .join('')}
      </div>
    </div>
    <div id="s-modal"></div>
  `;
  const $ = <T extends HTMLElement = HTMLElement>(id: string) =>
    container.querySelector<T>(`#${id}`)!;

  const langEl = $<HTMLSelectElement>('s-lang');
  langEl.value = lang;
  langEl.onchange = () => onLangChange(langEl.value as Lang);

  const themeCards = container.querySelectorAll<HTMLElement>('[data-theme-choice]');
  const showTheme = () => {
    themeCards.forEach((card) => {
      const active = card.dataset.themeChoice === savedTheme();
      card.classList.toggle('active', active);
      card.setAttribute('aria-pressed', String(active));
    });
  };
  themeCards.forEach((card) => {
    card.onclick = () => {
      applyTheme(card.dataset.themeChoice as Theme);
      showTheme();
    };
  });
  showTheme();

  const speedEl = $<HTMLInputElement>('s-speed');
  speedEl.oninput = () => {
    $('s-speed-val').textContent = speedEl.value;
    localStorage.setItem('link_trackpad_speed', speedEl.value);
  };

  const qualityEl = $<HTMLSelectElement>('s-quality');
  qualityEl.value = localStorage.getItem('link_default_quality') || 'auto';
  qualityEl.onchange = () => {
    localStorage.setItem('link_default_quality', qualityEl.value);
    showToast(tr.saved, 'success');
  };

  const switches = container.querySelectorAll<HTMLInputElement>('[data-permission]');
  const showPermissions = (saving = false) => {
    $('s-readonly').hidden = !readOnly();
    switches.forEach((el) => {
      const id = el.dataset.permission as Permission;
      el.checked = permissions[id];
      // Files can only be changed when they can be opened.
      el.disabled = saving || readOnly() || (id === 'allow_file_write' && !permissions.allow_files);
    });
  };
  const savePermission = async (id: Permission, on: boolean) => {
    if (id === 'allow_remote' && !on) {
      const accepted = await openConfirmDialog($('s-modal'), {
        title: tr.permRemoteOffTitle,
        message: tr.permRemoteOffText,
        confirmLabel: tr.turnOff,
        cancelLabel: tr.cancel,
        danger: true,
      });
      if (!accepted) {
        showPermissions();
        return;
      }
    }
    showPermissions(true);
    try {
      permissions = await apiFetch<HostPermissions>('/api/settings/permissions', {
        method: 'PUT',
        body: JSON.stringify({ ...permissions, [id]: on }),
      });
      onHostChange({ ...host, permissions });
      showToast(tr.saved, 'success');
    } catch (err) {
      showToast(describeError(tr, err), 'error');
    }
    showPermissions();
  };
  switches.forEach((el) => {
    el.onchange = () => void savePermission(el.dataset.permission as Permission, el.checked);
  });
  showPermissions();

  return () => {};
}
