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
import { openConfirmDialog, openTextDialog } from '../modal';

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
      <div class="row files-header" style="justify-content:space-between;margin-bottom:12px">
        <h2 style="margin:0;font-size:18px">${escapeHtml(tr.filesTitle)}</h2>
        <div class="row files-actions">
          <button type="button" class="btn sm" id="f-pin">${escapeHtml(tr.pinFolder)}</button>
          <button type="button" class="btn sm" id="f-mkdir" style="display:none">${escapeHtml(tr.newFolderBtn)}</button>
          <label class="btn sm primary" id="f-upload-lbl" style="display:none;cursor:pointer">
            ${escapeHtml(tr.uploadBtn)}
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
      <div id="f-upload-progress" style="margin-bottom:8px;font-size:12px;color:var(--accent-2)"></div>
      <div class="file-table-wrap">
        <table class="file-table">
          <thead>
            <tr><th>Name</th><th class="col-size">Size</th><th>Actions</th></tr>
          </thead>
          <tbody id="f-tbody"></tbody>
        </table>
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
  const modalHost = container.querySelector('#f-modal') as HTMLElement;

  const loadFavorites = async () => {
    favorites = await apiFetch<FavoriteEntry[]>('/api/files/favorites').catch(() => []);
    favsEl.innerHTML =
      favorites.length === 0
        ? ''
        : `<span style="font-size:12px;color:var(--muted)">★ ${escapeHtml(tr.favorites)}:</span>` +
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

    const segs = res.path.split('/').filter(Boolean);
    crumbsEl.innerHTML =
      (res.parent ? `<button type="button" class="btn sm" data-nav="${escapeHtml(res.parent)}">↑</button>` : '') +
      `<button type="button" class="btn sm" data-nav="/">/</button>` +
      segs
        .map((seg, i) => {
          const p = '/' + segs.slice(0, i + 1).join('/');
          return `<span style="color:var(--muted)">/</span><button type="button" class="btn sm" data-nav="${escapeHtml(p)}">${escapeHtml(seg)}</button>`;
        })
        .join('');

    crumbsEl.querySelectorAll<HTMLButtonElement>('[data-nav]').forEach((b) => {
      b.onclick = () => loadDir(b.dataset.nav || '/');
    });

    if (res.entries.length === 0) {
      tbodyEl.innerHTML = `<tr><td colspan="3" style="color:var(--muted)">${escapeHtml(tr.emptyFolder)}</td></tr>`;
      return;
    }

    tbodyEl.innerHTML = res.entries
      .map((entry) => {
        const icon = entry.is_dir ? '📁' : entry.is_video ? '🎬' : entry.is_image ? '🖼️' : entry.is_pdf ? '📄' : '📃';
        const canPreview = !entry.is_dir && (entry.is_image || entry.is_pdf || entry.is_text);
        const dlUrl = authQueryUrl(`/api/files/download?path=${encodeURIComponent(entry.path)}`);
        return `
          <tr>
            <td class="file-name-cell">
              <a href="#" class="file-link" data-open="${escapeHtml(entry.path)}" data-dir="${entry.is_dir ? '1' : '0'}">
                ${icon} ${escapeHtml(entry.name)}
              </a>
            </td>
            <td class="col-size" style="color:var(--muted);white-space:nowrap">${entry.is_dir ? '-' : formatBytes(entry.size)}</td>
            <td>
              <div class="row file-row-actions">
                ${canPreview ? `<button type="button" class="btn sm" data-preview="${escapeHtml(entry.path)}">${escapeHtml(tr.preview)}</button>` : ''}
                ${!entry.is_dir ? `<a class="btn sm" href="${dlUrl}" download="${escapeHtml(entry.name)}" style="text-decoration:none">${escapeHtml(tr.download)}</a>` : ''}
                ${res.writable ? `<button type="button" class="btn sm" data-rename="${escapeHtml(entry.path)}" data-name="${escapeHtml(entry.name)}">${escapeHtml(tr.rename)}</button><button type="button" class="btn sm danger" data-del="${escapeHtml(entry.path)}" data-name="${escapeHtml(entry.name)}">${escapeHtml(tr.delete)}</button>` : ''}
              </div>
            </td>
          </tr>
        `;
      })
      .join('');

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
        loadDir(currentPath);
      };
    });
  };

  const openPreview = async (entry: FileEntry) => {
    const dlUrl = authQueryUrl(`/api/files/download?path=${encodeURIComponent(entry.path)}`);
    let body = `<p><a class="btn primary" href="${dlUrl}" download="${escapeHtml(entry.name)}">${escapeHtml(tr.download)}</a></p>`;
    if (entry.is_image) {
      body = `<img class="preview-media" src="${dlUrl}" alt="${escapeHtml(entry.name)}">`;
    } else if (entry.is_pdf) {
      body = `<iframe src="${dlUrl}" style="width:100%;height:70dvh;border:none;border-radius:8px"></iframe>`;
    } else if (entry.is_text) {
      const txt = await apiFetch<string>(`/api/files/download?path=${encodeURIComponent(entry.path)}`);
      body = `<pre class="preview-text">${escapeHtml(txt.slice(0, 64_000))}</pre>`;
    }

    modalHost.innerHTML = `
      <div class="modal-backdrop" role="presentation">
        <div class="modal" role="dialog" aria-modal="true" aria-labelledby="f-prev-title">
          <div class="row" style="justify-content:space-between;margin-bottom:12px">
            <strong id="f-prev-title" style="word-break:break-word">${escapeHtml(entry.name)}</strong>
            <button type="button" class="btn sm" id="f-modal-close">${escapeHtml(tr.close)}</button>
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
    xhr.upload.onprogress = (ev) => {
      if (ev.lengthComputable) {
        const pct = Math.round((ev.loaded / ev.total) * 100);
        uploadProgress.textContent = `${tr.uploadBtn}: ${pct}%`;
      }
    };
    xhr.onload = () => {
      uploadProgress.textContent = '';
      loadDir(currentPath);
    };
    xhr.onerror = () => {
      uploadProgress.textContent = 'Upload failed';
    };
    xhr.send(form);
  };

  uploadInput.onchange = () => uploadFiles(uploadInput.files);

  cardEl.ondragover = (e) => {
    e.preventDefault();
    cardEl.classList.add('dropzone-active');
  };
  cardEl.ondragleave = () => cardEl.classList.remove('dropzone-active');
  cardEl.ondrop = (e) => {
    e.preventDefault();
    cardEl.classList.remove('dropzone-active');
    uploadFiles(e.dataTransfer?.files || null);
  };

  (container.querySelector('#f-pin') as HTMLButtonElement).onclick = async () => {
    const label = currentPath.split('/').filter(Boolean).pop() || 'Root';
    await apiFetch('/api/files/favorites', {
      method: 'POST',
      body: JSON.stringify({ label, path: currentPath }),
    });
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
      .map((r) => `<button type="button" class="btn sm" data-root="${escapeHtml(r)}">💾 ${escapeHtml(r)}</button>`)
      .join('');
    rootsEl.querySelectorAll<HTMLButtonElement>('[data-root]').forEach((b) => {
      b.onclick = () => loadDir(b.dataset.root || '');
    });
    await loadFavorites();
    if (roots[0]) await loadDir(roots[0]);
  })();

  return () => {};
}
