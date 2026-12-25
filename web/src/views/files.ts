import {
  ApiError,
  apiFetch,
  authQueryUrl,
  baseName,
  detectClientOs,
  escapeHtml,
  FavoriteEntry,
  fetchTextPreview,
  FileEntry,
  FileListResponse,
  formatBytes,
  HostInfo,
} from '../api';
import { onBack } from '../back';
import { describeError } from '../errors';
import { fill, Lang, t, Translations } from '../i18n';
import { icon, IconName } from '../icons';
import { openConfirmDialog, openModal, openTextDialog } from '../modal';
import { showToast } from '../toast';
import { UploadProgress, uploads } from '../uploads';

const SEARCH_DELAY_MS = 250;
/** Browsers drop downloads that are started at the same moment. */
const DOWNLOAD_GAP_MS = 400;

/** Text files that are not UTF-8 mostly come from an older Windows in the user's language. */
const LEGACY_ENCODING: Record<Lang, string> = { ko: 'euc-kr', en: 'windows-1252', zh: 'gb18030' };

function fileIcon(entry: FileEntry): string {
  const name = entry.name.toLowerCase();
  const [kind, iconName]: [string, IconName] = entry.is_dir
    ? ['folder', 'folder']
    : entry.is_video
      ? ['video', 'video']
      : entry.is_image
        ? ['image', 'image']
        : /\.(zip|tar|gz|bz2|xz|7z|rar)$/.test(name)
          ? ['archive', 'archive']
          : entry.is_text || /\.(ts|tsx|js|jsx|rs|py|json|toml|yaml|yml|md|sh|css|html)$/.test(name)
            ? ['code', 'code']
            : ['default', 'file'];
  return `<span class="file-icon-${kind}">${icon(iconName, 18)}</span>`;
}

function downloadUrl(entry: FileEntry): string {
  return authQueryUrl(`/api/files/download?path=${encodeURIComponent(entry.path)}&download=1`);
}

/** Windows writes its long paths with a prefix that says nothing to people. */
function displayPath(path: string): string {
  return path.replace(/^\\\\\?\\(UNC\\)?/, (_, unc) => (unc ? '\\\\' : ''));
}

/** The shared folder that contains `path`, and every folder on the way there. */
function crumbsOf(path: string, roots: string[]): Array<{ label: string; path: string }> {
  const sep = path.includes('\\') ? '\\' : '/';
  const inside = (root: string) => path === root || path.startsWith(root.endsWith(sep) ? root : root + sep);
  const root = roots.filter(inside).sort((a, b) => b.length - a.length)[0];
  if (root === undefined) return [{ label: displayPath(path), path }];
  const crumbs = [{ label: baseName(displayPath(root)), path: root }];
  let current = root;
  for (const part of path.slice(root.length).split(sep).filter(Boolean)) {
    current += (current.endsWith(sep) ? '' : sep) + part;
    crumbs.push({ label: part, path: current });
  }
  return crumbs;
}

function template(tr: Translations): string {
  const e = escapeHtml;
  return `
    <div class="card files-card" id="files-card">
      <div class="drop-overlay" aria-hidden="true">
        ${icon('upload', 34)}
        <span>${e(tr.dropFilesHere)}</span>
      </div>
      <div class="files-header">
        <h2 class="card-title">${icon('folder', 18)} ${e(tr.filesTitle)} <span class="badge warn" id="f-readonly" hidden>${e(tr.readOnlyBadge)}</span></h2>
        <div class="files-actions">
          <button type="button" class="btn" id="f-pin" hidden></button>
          <button type="button" class="btn" id="f-mkdir" hidden>${icon('plus', 15)} ${e(tr.newFolderBtn)}</button>
          <button type="button" class="btn primary" id="f-upload" hidden>${icon('upload', 15)} ${e(tr.uploadBtn)}</button>
          <input type="file" id="f-upload-input" multiple hidden>
        </div>
      </div>
      <div class="files-places" id="f-roots" role="group" aria-label="${e(tr.sharedFolders)}" hidden></div>
      <div class="files-places" id="f-favs" role="group" aria-label="${e(tr.favorites)}" hidden></div>
      <nav class="breadcrumbs" id="f-breadcrumbs" aria-label="${e(tr.filesTitle)}"></nav>
      <div class="files-filter">
        <input type="search" id="f-search" placeholder="${e(tr.searchFiles)}" aria-label="${e(tr.searchFiles)}" autocomplete="off" autocapitalize="off" spellcheck="false" enterkeyhint="search">
        <select id="f-sort" aria-label="${e(tr.sortBy)}">
          <option value="name">${e(tr.sortName)}</option>
          <option value="size">${e(tr.sortSize)}</option>
          <option value="mtime">${e(tr.sortTime)}</option>
        </select>
      </div>
      <div class="files-upload" id="f-upload-progress" role="status" hidden>
        <div class="files-upload-text"><span id="f-upload-text"></span><strong id="f-upload-pct"></strong></div>
        <button type="button" class="btn icon-btn" id="f-upload-cancel" aria-label="${e(tr.cancel)}">${icon('x', 15)}</button>
        <div class="upload-bar-wrap"><div class="upload-bar-fill" id="f-upload-fill"></div></div>
      </div>
      <div class="files-selection-bar" id="f-sel-bar" hidden>
        <strong id="f-sel-count" role="status"></strong>
        <button type="button" class="btn" id="f-batch-dl">${icon('download', 15)} <span>${e(tr.download)}</span></button>
        <button type="button" class="btn" id="f-batch-rename">${icon('edit', 15)} <span>${e(tr.rename)}</span></button>
        <button type="button" class="btn danger" id="f-batch-del">${icon('trash', 15)} <span>${e(tr.delete)}</span></button>
        <button type="button" class="btn icon-btn" id="f-sel-clear" aria-label="${e(tr.clearSelection)}">${icon('x', 15)}</button>
      </div>
      <table class="file-table">
        <thead>
          <tr>
            <th class="col-check"><label class="check"><input type="checkbox" id="f-sel-all" aria-label="${e(tr.selectAll)}"></label></th>
            <th>${e(tr.sortName)}</th>
            <th class="col-size">${e(tr.sortSize)}</th>
            <th class="col-time">${e(tr.sortTime)}</th>
            <th class="col-actions">${e(tr.itemActions)}</th>
          </tr>
        </thead>
        <tbody id="f-tbody"></tbody>
      </table>
      <p class="files-shortcut-bar">${e(tr.shortcutHint)}</p>
    </div>
    <div id="f-modal"></div>
  `;
}

export function mountFilesView(container: HTMLElement, host: HostInfo, lang: Lang): () => void {
  const tr = t(lang);
  if (!host.permissions.allow_files) {
    container.innerHTML = `<div class="empty-state">${icon('folder', 30)}<p>${escapeHtml(tr.filesDisabled)}</p></div>`;
    return () => {};
  }

  container.innerHTML = template(tr);
  const $ = <T extends HTMLElement = HTMLElement>(id: string) =>
    container.querySelector<T>(`#${id}`)!;
  const card = $('files-card');
  const crumbsEl = $('f-breadcrumbs');
  const listEl = $('f-tbody');
  const searchEl = $<HTMLInputElement>('f-search');
  const sortEl = $<HTMLSelectElement>('f-sort');
  const selectAllEl = $<HTMLInputElement>('f-sel-all');
  const uploadInput = $<HTMLInputElement>('f-upload-input');
  const modalHost = $('f-modal');

  let roots: string[] = [];
  let favorites: FavoriteEntry[] = [];
  /** The folder that is shown; empty before the first one was opened. */
  let currentPath = '';
  let parentPath = '';
  let entries: FileEntry[] = [];
  let writable = false;
  const selected = new Set<string>();
  let disposed = false;

  const entryAt = (path: string | undefined) => entries.find((entry) => entry.path === path);
  const selectedEntries = () => entries.filter((entry) => selected.has(entry.path));
  const formatTime = new Intl.DateTimeFormat(lang, { dateStyle: 'medium', timeStyle: 'short' });
  const showError = (err: unknown) => {
    // The app itself deals with a login that is no longer valid.
    if (!(err instanceof ApiError && err.status === 401)) showToast(describeError(tr, err), 'error');
  };

  // --- Folder -----------------------------------------------------------------------------------

  let requests = 0;
  /** Opens a folder, or loads the current one again. Only the answer to the latest call counts. */
  const load = async (path = currentPath): Promise<void> => {
    const moved = path !== currentPath;
    if (moved) searchEl.value = '';
    const query = searchEl.value.trim();
    const request = ++requests;
    const slow = window.setTimeout(() => card.setAttribute('aria-busy', 'true'), 300);
    let res: FileListResponse;
    try {
      res = await apiFetch<FileListResponse>(
        `/api/files/list?path=${encodeURIComponent(path)}&sort=${sortEl.value}&q=${encodeURIComponent(query)}`,
      );
    } catch (err) {
      if (request !== requests || disposed) return;
      card.removeAttribute('aria-busy');
      if (moved && currentPath) {
        // Stay in the folder that works.
        showToast(`${tr.loadFailed}: ${describeError(tr, err)}`, 'error');
      } else {
        showLoadError(path, err);
      }
      return;
    } finally {
      window.clearTimeout(slow);
    }
    if (request !== requests || disposed) return;
    card.removeAttribute('aria-busy');

    const hadFocus = listEl.contains(document.activeElement) || crumbsEl.contains(document.activeElement);
    const focused = focusedEntry();
    // After going up, the focus is on the folder that was left.
    const focusPath = moved ? currentPath : focused?.path;
    const focusIndex = moved || !focused ? 0 : entries.indexOf(focused);
    currentPath = res.path;
    parentPath = res.parent ?? '';
    entries = res.entries;
    writable = res.writable && !host.view_only;
    if (moved) selected.clear();
    for (const p of selected) if (!entryAt(p)) selected.delete(p);
    $('f-mkdir').hidden = !writable;
    $('f-upload').hidden = !writable;
    $('f-readonly').hidden = writable;
    showCrumbs();
    showPlaces();
    showEntries(query);
    showSelection();
    if (hadFocus) {
      const index = entries.findIndex((entry) => entry.path === focusPath);
      focusRow(index < 0 ? focusIndex : index);
    }
  };

  const showLoadError = (path: string, err: unknown) => {
    entries = [];
    selected.clear();
    showSelection();
    listEl.innerHTML = `
      <tr class="file-note"><td colspan="5">
        <strong>${escapeHtml(tr.loadFailed)}</strong>
        <p>${escapeHtml(describeError(tr, err))}</p>
        <button type="button" class="btn primary">${icon('refresh', 15)} ${escapeHtml(tr.retry)}</button>
      </td></tr>
    `;
    listEl.querySelector('button')!.onclick = () => (roots.length > 0 ? void load(path) : void start());
  };

  const showCrumbs = () => {
    const crumbs = crumbsOf(currentPath, roots);
    crumbsEl.innerHTML =
      `<button type="button" class="btn icon-btn" data-nav="${escapeHtml(parentPath)}" aria-label="${escapeHtml(tr.parentFolder)}" title="${escapeHtml(tr.parentFolder)}" ${parentPath ? '' : 'disabled'}>${icon('arrow-up', 16)}</button>` +
      crumbs
        .map((crumb, i) => {
          const last = i === crumbs.length - 1;
          return `${i > 0 ? `<span class="crumb-sep">${icon('chevron-right', 14)}</span>` : ''}<button type="button" class="btn crumb" data-nav="${escapeHtml(crumb.path)}" title="${escapeHtml(displayPath(crumb.path))}" ${last ? 'aria-current="page"' : ''}>${escapeHtml(crumb.label)}</button>`;
        })
        .join('');
  };

  const showEntries = (query: string) => {
    if (entries.length === 0) {
      listEl.innerHTML = `<tr class="file-note"><td colspan="5">${escapeHtml(query ? fill(tr.noMatches, { query }) : tr.emptyFolder)}</td></tr>`;
      return;
    }
    const iconButton = (action: string, name: IconName, label: string, cls = '') =>
      `<button type="button" class="btn icon-btn ${cls}" data-do="${action}" title="${escapeHtml(label)}" aria-label="${escapeHtml(label)}">${icon(name, 15)}</button>`;
    listEl.innerHTML = entries
      .map((entry) => {
        const size = entry.is_dir ? '' : formatBytes(entry.size);
        const time = entry.modified_ts ? formatTime.format(entry.modified_ts * 1000) : '';
        const name = escapeHtml(entry.name);
        return `
          <tr class="file-row" data-path="${escapeHtml(entry.path)}">
            <td class="col-check"><label class="check"><input type="checkbox" aria-label="${escapeHtml(fill(tr.selectItem, { name: entry.name }))}"></label></td>
            <td class="col-name">
              <button type="button" class="file-link" data-do="open">
                ${fileIcon(entry)}
                <span class="file-name">${name}<small class="file-meta">${escapeHtml([size, time].filter(Boolean).join(' · '))}</small></span>
              </button>
            </td>
            <td class="col-size">${escapeHtml(size)}</td>
            <td class="col-time">${escapeHtml(time)}</td>
            <td class="col-actions">
              <div class="file-row-actions">
                ${entry.is_dir ? '' : `<a class="btn icon-btn" href="${escapeHtml(downloadUrl(entry))}" download="${name}" title="${escapeHtml(tr.download)}" aria-label="${escapeHtml(tr.download)}">${icon('download', 15)}</a>`}
                ${writable ? iconButton('rename', 'edit', tr.rename, 'wide-only') + iconButton('delete', 'trash', tr.delete, 'danger wide-only') : ''}
              </div>
            </td>
          </tr>
        `;
      })
      .join('');
  };

  const showSelection = () => {
    const chosen = selectedEntries();
    const files = chosen.filter((entry) => !entry.is_dir);
    $('f-sel-bar').hidden = chosen.length === 0;
    $('f-sel-count').textContent = fill(tr.selectedCount, { n: chosen.length });
    $('f-batch-dl').hidden = files.length === 0;
    $('f-batch-rename').hidden = !writable || chosen.length !== 1;
    $('f-batch-del').hidden = !writable;
    selectAllEl.checked = entries.length > 0 && chosen.length === entries.length;
    selectAllEl.indeterminate = chosen.length > 0 && chosen.length < entries.length;
    selectAllEl.disabled = entries.length === 0;
    listEl.querySelectorAll<HTMLElement>('.file-row').forEach((row) => {
      const on = selected.has(row.dataset.path!);
      row.classList.toggle('selected', on);
      row.querySelector('input')!.checked = on;
    });
  };

  const toggleSelected = (path: string) => {
    if (!selected.delete(path)) selected.add(path);
    showSelection();
  };
  const selectAll = (on: boolean) => {
    selected.clear();
    if (on) entries.forEach((entry) => selected.add(entry.path));
    showSelection();
  };

  // --- Shared folders and favourites --------------------------------------------------------------

  const showPlaces = () => {
    const rootsEl = $('f-roots');
    rootsEl.hidden = roots.length < 2;
    rootsEl.innerHTML = roots
      .map(
        (root) =>
          `<button type="button" class="btn sm" data-nav="${escapeHtml(root)}">${icon('server', 13)} <span>${escapeHtml(displayPath(root))}</span></button>`,
      )
      .join('');

    const favsEl = $('f-favs');
    favsEl.hidden = favorites.length === 0;
    favsEl.innerHTML = favorites
      .map((fav) => {
        const remove = `${tr.removeFavorite}: ${fav.label}`;
        return `
          <span class="place">
            <button type="button" class="btn sm" data-nav="${escapeHtml(fav.path)}" title="${escapeHtml(displayPath(fav.path))}">${icon('star', 13)} <span>${escapeHtml(fav.label)}</span></button>
            ${host.view_only ? '' : `<button type="button" class="btn sm icon-btn" data-unpin="${escapeHtml(fav.path)}" title="${escapeHtml(remove)}" aria-label="${escapeHtml(remove)}">${icon('x', 12)}</button>`}
          </span>`;
      })
      .join('');

    const pinBtn = $('f-pin');
    const pinned = favorites.some((fav) => fav.path === currentPath);
    pinBtn.hidden = !currentPath || host.view_only === true;
    pinBtn.setAttribute('aria-pressed', String(pinned));
    pinBtn.innerHTML = `${icon('star', 15)} ${escapeHtml(pinned ? tr.removeFavorite : tr.addFavorite)}`;
  };

  const setFavorite = async (path: string, on: boolean) => {
    try {
      favorites = on
        ? await apiFetch<FavoriteEntry[]>('/api/files/favorites', {
            method: 'POST',
            body: JSON.stringify({ label: baseName(displayPath(path)), path }),
          })
        : await apiFetch<FavoriteEntry[]>(`/api/files/favorites?path=${encodeURIComponent(path)}`, {
            method: 'DELETE',
          });
      showToast(on ? tr.favoriteAdded : tr.favoriteRemoved, 'success');
    } catch (err) {
      showError(err);
    }
    if (!disposed) showPlaces();
  };

  // --- What can be done with files ----------------------------------------------------------------

  const download = (files: FileEntry[]) => {
    files.forEach((entry, i) => {
      window.setTimeout(() => {
        const a = document.createElement('a');
        a.href = downloadUrl(entry);
        a.download = entry.name;
        document.body.appendChild(a);
        a.click();
        a.remove();
      }, i * DOWNLOAD_GAP_MS);
    });
  };

  const rename = async (entry: FileEntry) => {
    const name = await openTextDialog(modalHost, {
      title: tr.rename,
      label: tr.renamePrompt,
      initialValue: entry.name,
      confirmLabel: tr.rename,
      cancelLabel: tr.cancel,
      submit: async (newName) => {
        if (newName === entry.name) return null;
        try {
          await apiFetch('/api/files/rename', {
            method: 'POST',
            body: JSON.stringify({ path: entry.path, new_name: newName }),
          });
          return null;
        } catch (err) {
          return err instanceof ApiError && err.status === 409 ? tr.nameTaken : describeError(tr, err);
        }
      },
    });
    if (name === null || name === entry.name || disposed) return;
    showToast(tr.renamed, 'success');
    void load();
  };

  const remove = async (targets: FileEntry[]) => {
    if (targets.length === 0) return;
    const accepted = await openConfirmDialog(modalHost, {
      title: tr.deleteTitle,
      message:
        targets.length === 1
          ? fill(tr.deleteOne, { name: targets[0].name })
          : fill(tr.deleteMany, { n: targets.length }),
      confirmLabel: tr.delete,
      cancelLabel: tr.cancel,
      danger: true,
    });
    if (!accepted) return;
    let deleted = 0;
    let problem: unknown = null;
    for (const entry of targets) {
      try {
        await apiFetch(`/api/files/item?path=${encodeURIComponent(entry.path)}`, { method: 'DELETE' });
        deleted++;
      } catch (err) {
        problem = err;
      }
    }
    if (deleted > 0) {
      showToast(deleted === 1 ? tr.deleted : fill(tr.deletedMany, { n: deleted }), 'success');
    }
    if (deleted < targets.length) {
      const error = describeError(tr, problem);
      showToast(fill(tr.deleteFailed, { n: targets.length - deleted, error }), 'error');
    }
    if (!disposed) void load();
  };

  const createFolder = async () => {
    const name = await openTextDialog(modalHost, {
      title: tr.newFolderTitle,
      label: tr.newFolderPrompt,
      confirmLabel: tr.confirm,
      cancelLabel: tr.cancel,
      submit: async (newName) => {
        if (entries.some((entry) => entry.name === newName)) return tr.nameTaken;
        try {
          await apiFetch('/api/files/mkdir', {
            method: 'POST',
            body: JSON.stringify({ dir: currentPath, name: newName }),
          });
          return null;
        } catch (err) {
          return describeError(tr, err);
        }
      },
    });
    if (name === null || disposed) return;
    showToast(tr.folderCreated, 'success');
    void load();
  };

  // --- Preview ------------------------------------------------------------------------------------

  /** HTML that shows the content of the file, or an explanation. */
  const previewHtml = async (entry: FileEntry): Promise<string> => {
    const url = escapeHtml(authQueryUrl(`/api/files/download?path=${encodeURIComponent(entry.path)}`));
    const name = escapeHtml(entry.name);
    const nothing = `<p class="modal-text">${escapeHtml(tr.previewFailed)}</p>`;
    if (entry.is_image) return `<img class="preview-media" src="${url}" alt="${name}">`;
    if (entry.is_video) return `<video class="preview-media" src="${url}" controls playsinline></video>`;
    if (entry.mime.startsWith('audio/')) return `<audio class="preview-media" src="${url}" controls></audio>`;
    if (entry.is_pdf) {
      // Phones show no pages of a PDF inside of a page, or only the first one.
      const canShow = navigator.pdfViewerEnabled !== false && !['ios', 'android'].includes(detectClientOs());
      return canShow ? `<iframe class="preview-pdf" src="${url}" title="${name}"></iframe>` : nothing;
    }
    if (!entry.is_text) return nothing;
    const { text, truncated } = await fetchTextPreview(entry.path, entry.size, LEGACY_ENCODING[lang]);
    if (!text) return `<p class="modal-text">${escapeHtml(tr.previewEmpty)}</p>`;
    return `
      <pre class="preview-text" tabindex="0">${escapeHtml(text)}</pre>
      ${truncated ? `<p class="field-hint">${escapeHtml(tr.previewTruncated)}</p>` : ''}
    `;
  };

  const openFile = (entry: FileEntry) => {
    const modal = openModal(modalHost, {
      title: entry.name,
      closeLabel: tr.close,
      wide: true,
      body: `
        <div class="preview" id="f-preview"><p class="modal-text">${escapeHtml(tr.loading)}</p></div>
        <div class="modal-actions">
          ${
            writable
              ? `<button type="button" class="btn danger" data-act="delete">${icon('trash', 15)} ${escapeHtml(tr.delete)}</button>
                 <button type="button" class="btn" data-act="rename">${icon('edit', 15)} ${escapeHtml(tr.rename)}</button>`
              : ''
          }
          <a class="btn primary" href="${escapeHtml(downloadUrl(entry))}" download="${escapeHtml(entry.name)}">${icon('download', 15)} ${escapeHtml(tr.download)} (${escapeHtml(formatBytes(entry.size))})</a>
        </div>
      `,
    });
    modal.el.querySelectorAll<HTMLElement>('[data-act]').forEach((button) => {
      button.onclick = () => {
        modal.close();
        void (button.dataset.act === 'delete' ? remove([entry]) : rename(entry));
      };
    });
    const previewEl = modal.el.querySelector<HTMLElement>('#f-preview')!;
    const showProblem = (text: string) => {
      previewEl.innerHTML = `<p class="modal-text">${escapeHtml(text)}</p>`;
    };
    previewHtml(entry).then(
      (html) => {
        previewEl.innerHTML = html;
        const media = previewEl.querySelector<HTMLElement>('img, video, audio');
        if (media) media.onerror = () => showProblem(tr.previewFailed);
      },
      (err) => showProblem(describeError(tr, err)),
    );
  };

  const open = (entry: FileEntry) => (entry.is_dir ? void load(entry.path) : openFile(entry));

  // --- Uploads ------------------------------------------------------------------------------------

  const upload = (files: File[]) => {
    if (files.length > 0) uploads.add(files, currentPath, tr);
  };
  const showUpload = (progress: UploadProgress | null) => {
    $('f-upload-progress').hidden = progress === null;
    if (!progress) return;
    const { name, number, total, percent } = progress;
    const count = total > 1 ? ` (${fill(tr.uploadCount, { n: number, total })})` : '';
    $('f-upload-text').textContent = fill(tr.uploading, { name }) + count;
    $('f-upload-pct').textContent = `${percent}%`;
    $('f-upload-fill').style.width = `${percent}%`;
  };
  uploads.onProgress = showUpload;
  uploads.onSaved = () => void load();
  showUpload(uploads.progress);
  $('f-upload-cancel').onclick = () => uploads.cancel();

  $('f-upload').onclick = () => uploadInput.click();
  uploadInput.onchange = () => {
    const files = Array.from(uploadInput.files ?? []);
    // Otherwise choosing the same file again does nothing.
    uploadInput.value = '';
    upload(files);
  };

  let dragDepth = 0;
  const showDrop = () => card.classList.toggle('dropzone-active', dragDepth > 0 && writable);
  const carriesFiles = (e: DragEvent) => e.dataTransfer?.types.includes('Files') === true;
  card.ondragenter = (e) => {
    if (!carriesFiles(e)) return;
    e.preventDefault();
    dragDepth++;
    showDrop();
  };
  card.ondragover = (e) => {
    if (!carriesFiles(e)) return;
    e.preventDefault();
    e.dataTransfer!.dropEffect = writable ? 'copy' : 'none';
  };
  card.ondragleave = () => {
    dragDepth = Math.max(0, dragDepth - 1);
    showDrop();
  };
  card.ondrop = (e) => {
    if (!carriesFiles(e)) return;
    e.preventDefault();
    dragDepth = 0;
    showDrop();
    if (!writable) return;
    const items = Array.from(e.dataTransfer!.items).filter((item) => item.kind === 'file');
    const files = items
      .filter((item) => item.webkitGetAsEntry()?.isDirectory !== true)
      .map((item) => item.getAsFile())
      .filter((file) => file !== null);
    if (files.length < items.length) showToast(tr.uploadNoFolders, 'warn');
    upload(files);
  };

  // --- Buttons ------------------------------------------------------------------------------------

  card.addEventListener('click', (e) => {
    const target = (e.target as HTMLElement).closest<HTMLElement>('[data-nav], [data-unpin], [data-do]');
    if (!target) return;
    if (target.dataset.nav) {
      void load(target.dataset.nav);
    } else if (target.dataset.unpin) {
      void setFavorite(target.dataset.unpin, false);
    } else {
      const entry = entryAt(target.closest<HTMLElement>('.file-row')?.dataset.path);
      if (!entry) return;
      if (target.dataset.do === 'open') open(entry);
      if (target.dataset.do === 'rename') void rename(entry);
      if (target.dataset.do === 'delete') void remove([entry]);
    }
  });
  listEl.addEventListener('change', (e) => {
    const path = (e.target as HTMLElement).closest<HTMLElement>('.file-row')?.dataset.path;
    if (path) toggleSelected(path);
  });
  selectAllEl.onchange = () => selectAll(selectAllEl.checked);
  $('f-sel-clear').onclick = () => selectAll(false);
  $('f-batch-dl').onclick = () => download(selectedEntries().filter((entry) => !entry.is_dir));
  $('f-batch-rename').onclick = () => void rename(selectedEntries()[0]);
  $('f-batch-del').onclick = () => void remove(selectedEntries());
  $('f-mkdir').onclick = () => void createFolder();
  $('f-pin').onclick = () =>
    void setFavorite(currentPath, !favorites.some((fav) => fav.path === currentPath));

  let searchTimer = 0;
  searchEl.oninput = () => {
    window.clearTimeout(searchTimer);
    searchTimer = window.setTimeout(() => void load(), SEARCH_DELAY_MS);
  };
  sortEl.onchange = () => void load();

  // --- Keyboard -----------------------------------------------------------------------------------

  const focusedEntry = () =>
    entryAt(document.activeElement?.closest<HTMLElement>('.file-row')?.dataset.path);
  const focusRow = (index: number) => {
    const links = listEl.querySelectorAll<HTMLElement>('.file-link');
    links[Math.min(Math.max(index, 0), links.length - 1)]?.focus();
  };

  const onKey = (e: KeyboardEvent) => {
    if (e.altKey || document.querySelector('.modal-backdrop')) return;
    if (document.activeElement?.matches('select, input:not([type=checkbox])')) return;
    const current = focusedEntry();
    const index = current ? entries.indexOf(current) : -1;
    const targets = selected.size > 0 ? selectedEntries() : current ? [current] : [];

    if (e.ctrlKey || e.metaKey) {
      if (e.code !== 'KeyA') return;
      selectAll(true);
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      focusRow(index < 0 ? 0 : index + (e.key === 'ArrowDown' ? 1 : -1));
    } else if (e.key === ' ' && current) {
      toggleSelected(current.path);
    } else if (e.key === 'Backspace' && parentPath) {
      void load(parentPath);
    } else if (e.key === 'F2' && writable && targets.length === 1) {
      void rename(targets[0]);
    } else if (e.key === 'F7' && writable) {
      void createFolder();
    } else if (e.key === 'Delete' && writable && targets.length > 0) {
      void remove(targets);
    } else {
      return;
    }
    e.preventDefault();
  };
  window.addEventListener('keydown', onKey);
  const forgetBack = onBack(() => {
    if (selected.size > 0) selectAll(false);
    else if (parentPath) void load(parentPath);
    else return false;
    return true;
  });

  // --- Start --------------------------------------------------------------------------------------

  const start = async () => {
    listEl.innerHTML = `<tr class="file-note"><td colspan="5">${escapeHtml(tr.loading)}</td></tr>`;
    try {
      [roots, favorites] = await Promise.all([
        apiFetch<string[]>('/api/files/roots'),
        apiFetch<FavoriteEntry[]>('/api/files/favorites').catch(() => []),
      ]);
    } catch (err) {
      if (!disposed) showLoadError('', err);
      return;
    }
    if (!disposed) await load(roots[0] ?? '');
  };
  void start();

  return () => {
    disposed = true;
    window.clearTimeout(searchTimer);
    window.removeEventListener('keydown', onKey);
    forgetBack();
    uploads.onProgress = () => {};
    uploads.onSaved = () => {};
  };
}
