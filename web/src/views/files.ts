import {
  apiFetch,
  authQueryUrl,
  escapeHtml,
  FavoriteEntry,
  FileEntry,
  FileListResponse,
  formatBytes,
  getSavedToken,
  HostInfo,
} from '../api';
import { Lang, t } from '../i18n';
import { icon } from '../icons';
import { openConfirmDialog, openTextDialog } from '../modal';
import { showToast } from '../toast';

function renderFileIcon(entry: FileEntry): string {
  if (entry.is_dir) return `<span class="file-icon-folder">${icon('folder', 16)}</span>`;
  if (entry.is_video) return `<span class="file-icon-video">${icon('video', 16)}</span>`;
  if (entry.is_image) return `<span class="file-icon-image">${icon('image', 16)}</span>`;
  const lower = entry.name.toLowerCase();
  if (/\.(zip|tar|gz|bz2|xz|7z|rar)$/.test(lower)) {
    return `<span class="file-icon-archive">${icon('archive', 16)}</span>`;
  }
  if (entry.is_text || /\.(ts|tsx|js|jsx|rs|py|json|toml|yaml|yml|md|sh|css|html)$/.test(lower)) {
    return `<span class="file-icon-code">${icon('code', 16)}</span>`;
  }
  return `<span class="file-icon-default">${icon('file', 16)}</span>`;
}

export function mountFilesView(container: HTMLElement, host: HostInfo, lang: Lang): () => void {
  const tr = t(lang);
  if (!host.permissions.allow_files) {
    container.innerHTML = `<div class="card"><p>${escapeHtml(tr.filesDisabled)}</p></div>`;
    return () => {};
  }

  let currentPath = '';
  let currentSort = 'name';
  let currentQuery = '';
  let roots: string[] = [];
  let favorites: FavoriteEntry[] = [];

  container.innerHTML = `
    <div class="card" id="files-card">
      <div class="drop-overlay">
        ${icon('upload', 34)}
        <span>${escapeHtml(tr.dropFilesHere)}</span>
      </div>
      <div class="row files-header" style="justify-content:space-between;margin-bottom:14px">
        <div class="row" style="gap:8px;align-items:center">
          <h2 class="card-title">${icon('folder', 18)} ${escapeHtml(tr.filesTitle)}</h2>
          <span class="badge" id="f-write-badge" style="display:none"></span>
        </div>
        <div class="row files-actions">
          <button type="button" class="btn sm" id="f-pin">${icon('star', 14)} ${escapeHtml(tr.pinFolder)}</button>
          <button type="button" class="btn sm" id="f-mkdir" style="display:none">${icon('plus', 14)} ${escapeHtml(tr.newFolderBtn)}</button>
          <label class="btn sm primary" id="f-upload-lbl" style="display:none;cursor:pointer">
            ${icon('upload', 14)} ${escapeHtml(tr.uploadBtn)}
            <input type="file" id="f-upload-input" multiple hidden>
          </label>
        </div>
      </div>
      <div class="row" id="f-roots" style="margin-bottom:8px"></div>
      <div class="row" id="f-favs" style="margin-bottom:10px"></div>
      <div class="breadcrumbs" id="f-breadcrumbs"></div>
      <div class="row files-filter-row" style="margin-bottom:12px">
        <input type="search" id="f-search" placeholder="${escapeHtml(tr.searchFiles)}" style="flex:1;min-width:160px">
        <select id="f-sort" style="width:auto">
          <option value="name">${escapeHtml(tr.sortName)}</option>
          <option value="size">${escapeHtml(tr.sortSize)}</option>
          <option value="mtime">${escapeHtml(tr.sortTime)}</option>
        </select>
      </div>
      <div id="f-upload-progress" style="display:none;margin-bottom:12px">
        <div class="row" style="justify-content:space-between;font-size:12px;color:var(--accent-2)">
          <span id="f-upload-text"></span>
          <strong id="f-upload-pct">0%</strong>
        </div>
        <div class="upload-bar-wrap"><div class="upload-bar-fill" id="f-upload-fill" style="width:0%"></div></div>
      </div>
      <div class="files-selection-bar" id="f-sel-bar" style="display:none">
        <span id="f-sel-count"></span>
        <div class="row" style="gap:6px">
          <button type="button" class="btn sm" id="f-batch-dl">${icon('download', 13)} ${escapeHtml(tr.batchDownload)}</button>
          <button type="button" class="btn sm danger" id="f-batch-del" style="display:none">${icon('trash', 13)} ${escapeHtml(tr.batchDelete)}</button>
        </div>
      </div>
      <div class="file-table-wrap">
        <table class="file-table">
          <thead>
            <tr><th style="width:32px"><input type="checkbox" id="f-sel-all" aria-label="${escapeHtml(tr.selectAll)}"></th><th>Name</th><th class="col-size">Size</th><th>Actions</th></tr>
          </thead>
          <tbody id="f-tbody"></tbody>
        </table>
      </div>
      <div class="files-shortcut-bar">
        <span>${escapeHtml(tr.shortcutHint)}</span>
      </div>
    </div>
    <div id="f-modal"></div>
  `;

  const cardEl = container.querySelector('#files-card') as HTMLElement;
  const rootsEl = container.querySelector('#f-roots') as HTMLElement;
  const favsEl = container.querySelector('#f-favs') as HTMLElement;
  const crumbsEl = container.querySelector('#f-breadcrumbs') as HTMLElement;
  const tbodyEl = container.querySelector('#f-tbody') as HTMLElement;
  const searchEl = container.querySelector('#f-search') as HTMLInputElement;
  const sortEl = container.querySelector('#f-sort') as HTMLSelectElement;
  const mkdirBtn = container.querySelector('#f-mkdir') as HTMLButtonElement;
  const uploadLbl = container.querySelector('#f-upload-lbl') as HTMLElement;
  const uploadInput = container.querySelector('#f-upload-input') as HTMLInputElement;
  const uploadProgress = container.querySelector('#f-upload-progress') as HTMLElement;
  const uploadText = container.querySelector('#f-upload-text') as HTMLElement;
  const uploadPct = container.querySelector('#f-upload-pct') as HTMLElement;
  const uploadFill = container.querySelector('#f-upload-fill') as HTMLElement;
  const modalHost = container.querySelector('#f-modal') as HTMLElement;
  const writeBadge = container.querySelector('#f-write-badge') as HTMLElement;
  const selBar = container.querySelector('#f-sel-bar') as HTMLElement;
  const selCountEl = container.querySelector('#f-sel-count') as HTMLElement;
  const selAllChk = container.querySelector('#f-sel-all') as HTMLInputElement;
  const batchDlBtn = container.querySelector('#f-batch-dl') as HTMLButtonElement;
  const batchDelBtn = container.querySelector('#f-batch-del') as HTMLButtonElement;

  let currentEntries: FileEntry[] = [];
  let currentWritable = false;
  const selectedPaths = new Set<string>();

  const updateSelectionUi = () => {
    const count = selectedPaths.size;
    selBar.style.display = count > 0 ? 'flex' : 'none';
    selCountEl.textContent = `${count} ${tr.selectedCount}`;
    batchDelBtn.style.display = currentWritable && count > 0 ? 'inline-flex' : 'none';
    selAllChk.checked = currentEntries.length > 0 && count === currentEntries.length;
    tbodyEl.querySelectorAll<HTMLTableRowElement>('tr[data-path]').forEach((row) => {
      const p = row.dataset.path || '';
      const isSel = selectedPaths.has(p);
      row.classList.toggle('selected', isSel);
      const cb = row.querySelector<HTMLInputElement>('input[type="checkbox"]');
      if (cb) cb.checked = isSel;
    });
  };

  selAllChk.onchange = () => {
    selectedPaths.clear();
    if (selAllChk.checked) {
      currentEntries.forEach((e) => selectedPaths.add(e.path));
    }
    updateSelectionUi();
  };

  batchDlBtn.onclick = () => {
    const targets = currentEntries.filter((e) => !e.is_dir && selectedPaths.has(e.path));
    targets.forEach((entry) => {
      const a = document.createElement('a');
      a.href = authQueryUrl(`/api/files/download?path=${encodeURIComponent(entry.path)}&download=1`);
      a.download = entry.name;
      document.body.appendChild(a);
      a.click();
      a.remove();
    });
  };

  batchDelBtn.onclick = async () => {
    const paths = Array.from(selectedPaths);
    if (paths.length === 0) return;
    const ok = await openConfirmDialog(modalHost, {
      title: tr.deleteTitle,
      message: `${tr.deleteConfirm} (${paths.length})`,
      confirmLabel: tr.delete,
      cancelLabel: tr.cancel,
      danger: true,
    });
    if (!ok) return;
    for (const p of paths) {
      await apiFetch(`/api/files/item?path=${encodeURIComponent(p)}`, { method: 'DELETE' });
    }
    selectedPaths.clear();
    showToast(tr.fileDeleted, 'warn');
    loadDir(currentPath);
  };

  const loadFavorites = async () => {
    favorites = await apiFetch<FavoriteEntry[]>('/api/files/favorites').catch(() => []);
    favsEl.innerHTML =
      favorites.length === 0
        ? ''
        : `<span style="font-size:12px;color:var(--muted);display:inline-flex;align-items:center;gap:4px">${icon('star', 13)} ${escapeHtml(tr.favorites)}:</span>` +
          favorites
            .map(
              (f) =>
                `<button type="button" class="btn sm" data-fav="${escapeHtml(f.path)}">${escapeHtml(f.label)}</button>`,
            )
            .join('');
    favsEl.querySelectorAll<HTMLButtonElement>('[data-fav]').forEach((b) => {
      b.onclick = () => loadDir(b.dataset.fav || '');
    });
  };

  const loadDir = async (dirPath: string) => {
    currentPath = dirPath;
    const url = `/api/files/list?path=${encodeURIComponent(dirPath)}&sort=${encodeURIComponent(currentSort)}&q=${encodeURIComponent(currentQuery)}`;
    const res = await apiFetch<FileListResponse>(url);
    currentPath = res.path;

    mkdirBtn.style.display = res.writable ? 'inline-flex' : 'none';
    uploadLbl.style.display = res.writable ? 'inline-flex' : 'none';
    currentEntries = res.entries;
    currentWritable = res.writable;
    selectedPaths.clear();
    writeBadge.style.display = 'inline-flex';
    writeBadge.className = res.writable ? 'badge ok' : 'badge warn';
    writeBadge.textContent = res.writable ? tr.writableBadge : tr.readOnlyBadge;
    updateSelectionUi();

    const matchedRoot = roots
      .filter((r) => res.path.startsWith(r))
      .sort((a, b) => b.length - a.length)[0];
    const sep = (matchedRoot || res.path).includes('\\') ? '\\' : '/';
    const crumbs: Array<{ label: string; path: string }> = [];
    if (matchedRoot) {
      crumbs.push({ label: matchedRoot, path: matchedRoot });
      const rest = res.path.slice(matchedRoot.length).replace(/^[/\\]+/, '');
      let acc = matchedRoot;
      for (const seg of rest.split(/[/\\]+/).filter(Boolean)) {
        if (!acc.endsWith('/') && !acc.endsWith('\\')) acc += sep;
        acc += seg;
        crumbs.push({ label: seg, path: acc });
      }
    } else {
      const segs = res.path.split(/[/\\]+/).filter(Boolean);
      crumbs.push({ label: sep, path: sep });
      let acc = '';
      for (const seg of segs) {
        acc = acc ? `${acc}${sep}${seg}` : sep === '/' ? `/${seg}` : seg;
        crumbs.push({ label: seg, path: acc });
      }
    }
    crumbsEl.innerHTML =
      (res.parent
        ? `<button type="button" class="btn sm icon-btn" data-nav="${escapeHtml(res.parent)}" title="Up">${icon('arrow-up', 14)}</button>`
        : '') +
      crumbs
        .map((c, idx) => {
          const chevron =
            idx === 0
              ? ''
              : `<span style="color:var(--muted);display:inline-flex">${icon('chevron-right', 14)}</span>`;
          return `${chevron}<button type="button" class="btn sm" data-nav="${escapeHtml(c.path)}">${escapeHtml(c.label)}</button>`;
        })
        .join('');

    crumbsEl.querySelectorAll<HTMLButtonElement>('[data-nav]').forEach((b) => {
      b.onclick = () => loadDir(b.dataset.nav || '/');
    });

    if (res.entries.length === 0) {
      tbodyEl.innerHTML = `<tr><td colspan="4" style="color:var(--muted);padding:18px 8px;text-align:center">${escapeHtml(tr.emptyFolder)}</td></tr>`;
      return;
    }

    tbodyEl.innerHTML = res.entries
      .map((entry) => {
        const canPreview = !entry.is_dir && (entry.is_image || entry.is_pdf || entry.is_text);
        const dlUrl = authQueryUrl(
          `/api/files/download?path=${encodeURIComponent(entry.path)}&download=1`,
        );
        return `
          <tr class="file-row" data-path="${escapeHtml(entry.path)}">
            <td><input type="checkbox" class="f-row-chk" data-chk="${escapeHtml(entry.path)}" aria-label="${escapeHtml(entry.name)}"></td>
            <td class="file-name-cell">
              <a href="#" class="file-link" data-open="${escapeHtml(entry.path)}" data-dir="${entry.is_dir ? '1' : '0'}">
                ${renderFileIcon(entry)}
                <span>${escapeHtml(entry.name)}</span>
              </a>
            </td>
            <td class="col-size" style="color:var(--muted);white-space:nowrap">${entry.is_dir ? '-' : formatBytes(entry.size)}</td>
            <td>
              <div class="row file-row-actions">
                ${canPreview ? `<button type="button" class="btn sm" data-preview="${escapeHtml(entry.path)}">${icon('search', 13)} ${escapeHtml(tr.preview)}</button>` : ''}
                ${!entry.is_dir ? `<a class="btn sm" href="${escapeHtml(dlUrl)}" download="${escapeHtml(entry.name)}" style="text-decoration:none">${icon('download', 13)} ${escapeHtml(tr.download)}</a>` : ''}
                ${res.writable ? `<button type="button" class="btn sm icon-btn" data-rename="${escapeHtml(entry.path)}" data-name="${escapeHtml(entry.name)}" title="${escapeHtml(tr.rename)}" aria-label="${escapeHtml(tr.rename)}">${icon('edit', 13)}</button><button type="button" class="btn sm icon-btn danger" data-del="${escapeHtml(entry.path)}" data-name="${escapeHtml(entry.name)}" title="${escapeHtml(tr.delete)}" aria-label="${escapeHtml(tr.delete)}">${icon('trash', 13)}</button>` : ''}
              </div>
            </td>
          </tr>
        `;
      })
      .join('');

    tbodyEl.querySelectorAll<HTMLInputElement>('.f-row-chk').forEach((chk) => {
      chk.onchange = () => {
        const p = chk.dataset.chk || '';
        if (chk.checked) selectedPaths.add(p);
        else selectedPaths.delete(p);
        updateSelectionUi();
      };
    });

    tbodyEl.querySelectorAll<HTMLAnchorElement>('[data-open]').forEach((a) => {
      a.onclick = (e) => {
        e.preventDefault();
        const p = a.dataset.open || '';
        if (a.dataset.dir === '1') {
          loadDir(p);
        } else {
          const entry = res.entries.find((x) => x.path === p);
          if (entry) openPreview(entry);
        }
      };
    });

    tbodyEl.querySelectorAll<HTMLButtonElement>('[data-preview]').forEach((b) => {
      b.onclick = () => {
        const entry = res.entries.find((x) => x.path === b.dataset.preview);
        if (entry) openPreview(entry);
      };
    });

    tbodyEl.querySelectorAll<HTMLButtonElement>('[data-rename]').forEach((b) => {
      b.onclick = async () => {
        const oldPath = b.dataset.rename || '';
        const newName = await openTextDialog(modalHost, {
          title: tr.renameTitle,
          label: tr.renamePrompt,
          initialValue: b.dataset.name || '',
          confirmLabel: tr.confirm,
          cancelLabel: tr.cancel,
        });
        if (!newName || !newName.trim()) return;
        await apiFetch('/api/files/rename', {
          method: 'POST',
          body: JSON.stringify({ path: oldPath, new_name: newName.trim() }),
        });
        showToast(tr.fileRenamed, 'success');
        loadDir(currentPath);
      };
    });

    tbodyEl.querySelectorAll<HTMLButtonElement>('[data-del]').forEach((b) => {
      b.onclick = async () => {
        const name = b.dataset.name || '';
        const ok = await openConfirmDialog(modalHost, {
          title: tr.deleteTitle,
          message: name ? `${tr.deleteConfirm} (${name})` : tr.deleteConfirm,
          confirmLabel: tr.delete,
          cancelLabel: tr.cancel,
          danger: true,
        });
        if (!ok) return;
        await apiFetch(`/api/files/item?path=${encodeURIComponent(b.dataset.del || '')}`, {
          method: 'DELETE',
        });
        showToast(tr.fileDeleted, 'warn');
        loadDir(currentPath);
      };
    });
  };

  const openPreview = async (entry: FileEntry) => {
    const inlineUrl = authQueryUrl(`/api/files/download?path=${encodeURIComponent(entry.path)}`);
    const dlUrl = authQueryUrl(
      `/api/files/download?path=${encodeURIComponent(entry.path)}&download=1`,
    );
    let body = `<p><a class="btn primary" href="${escapeHtml(dlUrl)}" download="${escapeHtml(entry.name)}" style="text-decoration:none">${icon('download', 14)} ${escapeHtml(tr.download)}</a></p>`;
    if (entry.is_image) {
      body = `<img class="preview-media" src="${escapeHtml(inlineUrl)}" alt="${escapeHtml(entry.name)}">`;
    } else if (entry.is_pdf) {
      body = `<iframe src="${escapeHtml(inlineUrl)}" style="width:100%;height:70dvh;border:none;border-radius:8px"></iframe>`;
    } else if (entry.is_text) {
      const txt = await apiFetch<string>(`/api/files/download?path=${encodeURIComponent(entry.path)}`);
      body = `<pre class="preview-text">${escapeHtml(txt.slice(0, 64_000))}</pre>`;
    }

    modalHost.innerHTML = `
      <div class="modal-backdrop" role="presentation">
        <div class="modal" role="dialog" aria-modal="true" aria-labelledby="f-prev-title">
          <div class="row" style="justify-content:space-between;margin-bottom:14px">
            <strong id="f-prev-title" style="word-break:break-word;display:inline-flex;align-items:center;gap:8px">${renderFileIcon(entry)} ${escapeHtml(entry.name)}</strong>
            <div class="row" style="gap:6px">
              <a class="btn sm" href="${escapeHtml(dlUrl)}" download="${escapeHtml(entry.name)}" style="text-decoration:none">${icon('download', 13)} ${escapeHtml(tr.download)}</a>
              <button type="button" class="btn sm icon-btn" id="f-modal-close" aria-label="${escapeHtml(tr.close)}">${icon('x', 15)}</button>
            </div>
          </div>
          ${body}
        </div>
      </div>
    `;
    const closePrev = () => {
      window.removeEventListener('keydown', onEsc, true);
      modalHost.innerHTML = '';
    };
    const onEsc = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        closePrev();
      }
    };
    window.addEventListener('keydown', onEsc, true);
    (modalHost.querySelector('.modal-backdrop') as HTMLElement).onclick = (e) => {
      if (e.target === e.currentTarget) closePrev();
    };
    (modalHost.querySelector('#f-modal-close') as HTMLButtonElement).onclick = closePrev;
  };

  const uploadFiles = (files: FileList | null) => {
    if (!files || files.length === 0) return;
    const form = new FormData();
    for (const f of Array.from(files)) {
      form.append('file', f, f.name);
    }
    const xhr = new XMLHttpRequest();
    xhr.open('POST', `/api/files/upload?dir=${encodeURIComponent(currentPath)}`);
    const token = getSavedToken();
    if (token) xhr.setRequestHeader('Authorization', `Bearer ${token}`);
    uploadProgress.style.display = 'block';
    uploadText.textContent = `${tr.uploadBtn} (${files.length})`;
    uploadPct.textContent = '0%';
    uploadFill.style.width = '0%';

    xhr.upload.onprogress = (ev) => {
      if (ev.lengthComputable) {
        const pct = Math.round((ev.loaded / ev.total) * 100);
        uploadPct.textContent = `${pct}%`;
        uploadFill.style.width = `${pct}%`;
      }
    };
    xhr.onload = () => {
      uploadProgress.style.display = 'none';
      showToast(tr.uploadComplete, 'success');
      loadDir(currentPath);
    };
    xhr.onerror = () => {
      uploadProgress.style.display = 'none';
      showToast(tr.uploadFailed, 'error');
    };
    xhr.send(form);
  };

  uploadInput.onchange = () => uploadFiles(uploadInput.files);

  let dragDepth = 0;
  cardEl.ondragenter = (e) => {
    e.preventDefault();
    dragDepth++;
    cardEl.classList.add('dropzone-active');
  };
  cardEl.ondragover = (e) => {
    e.preventDefault();
  };
  cardEl.ondragleave = () => {
    dragDepth = Math.max(0, dragDepth - 1);
    if (dragDepth === 0) cardEl.classList.remove('dropzone-active');
  };
  cardEl.ondrop = (e) => {
    e.preventDefault();
    dragDepth = 0;
    cardEl.classList.remove('dropzone-active');
    uploadFiles(e.dataTransfer?.files || null);
  };

  (container.querySelector('#f-pin') as HTMLButtonElement).onclick = async () => {
    const label = currentPath.split('/').filter(Boolean).pop() || 'Root';
    await apiFetch('/api/files/favorites', {
      method: 'POST',
      body: JSON.stringify({ label, path: currentPath }),
    });
    showToast(tr.folderPinned, 'success');
    loadFavorites();
  };

  mkdirBtn.onclick = async () => {
    const name = await openTextDialog(modalHost, {
      title: tr.newFolderTitle,
      label: tr.newFolderPrompt,
      confirmLabel: tr.confirm,
      cancelLabel: tr.cancel,
    });
    if (!name || !name.trim()) return;
    await apiFetch('/api/files/mkdir', {
      method: 'POST',
      body: JSON.stringify({ dir: currentPath, name: name.trim() }),
    });
    showToast(tr.folderCreated, 'success');
    loadDir(currentPath);
  };

  searchEl.oninput = () => {
    currentQuery = searchEl.value;
    loadDir(currentPath);
  };

  sortEl.onchange = () => {
    currentSort = sortEl.value;
    loadDir(currentPath);
  };

  (async () => {
    roots = await apiFetch<string[]>('/api/files/roots').catch(() => []);
    rootsEl.innerHTML = roots
      .map((r) => `<button type="button" class="btn sm" data-root="${escapeHtml(r)}">${icon('server', 13)} ${escapeHtml(r)}</button>`)
      .join('');
    rootsEl.querySelectorAll<HTMLButtonElement>('[data-root]').forEach((b) => {
      b.onclick = () => loadDir(b.dataset.root || '');
    });
    await loadFavorites();
    if (roots[0]) await loadDir(roots[0]);
  })();

  return () => {};
}
