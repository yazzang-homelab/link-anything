import { escapeHtml } from './api';
import { icon } from './icons';

export interface TextDialogOptions {
  title: string;
  label?: string;
  placeholder?: string;
  initialValue?: string;
  confirmLabel: string;
  cancelLabel: string;
}

export interface ConfirmDialogOptions {
  title: string;
  message: string;
  confirmLabel: string;
  cancelLabel: string;
  danger?: boolean;
}

export function openTextDialog(
  host: HTMLElement,
  opts: TextDialogOptions,
): Promise<string | null> {
  return new Promise((resolve) => {
    const prevFocus = document.activeElement as HTMLElement | null;
    host.innerHTML = `
      <div class="modal-backdrop" role="presentation">
        <div class="modal modal-sm" role="dialog" aria-modal="true" aria-labelledby="dlg-title">
          <div class="row" style="justify-content:space-between;margin-bottom:14px">
            <strong id="dlg-title" style="font-size:15px">${escapeHtml(opts.title)}</strong>
            <button type="button" class="btn sm icon-btn" id="dlg-x" aria-label="${escapeHtml(opts.cancelLabel)}">${icon('x', 15)}</button>
          </div>
          <form id="dlg-form">
            <div class="field">
              ${opts.label ? `<label for="dlg-input">${escapeHtml(opts.label)}</label>` : ''}
              <input type="text" id="dlg-input" value="${escapeHtml(opts.initialValue || '')}" placeholder="${escapeHtml(opts.placeholder || '')}" autocomplete="off">
            </div>
            <div class="row" style="justify-content:flex-end;margin-top:14px">
              <button type="button" class="btn" id="dlg-cancel">${escapeHtml(opts.cancelLabel)}</button>
              <button type="submit" class="btn primary">${escapeHtml(opts.confirmLabel)}</button>
            </div>
          </form>
        </div>
      </div>
    `;

    const input = host.querySelector('#dlg-input') as HTMLInputElement;
    const form = host.querySelector('#dlg-form') as HTMLFormElement;
    const backdrop = host.querySelector('.modal-backdrop') as HTMLElement;

    const finish = (val: string | null) => {
      window.removeEventListener('keydown', onKey, true);
      host.innerHTML = '';
      prevFocus?.focus?.();
      resolve(val);
    };

    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        finish(null);
      }
    };
    window.addEventListener('keydown', onKey, true);

    backdrop.onclick = (e) => {
      if (e.target === backdrop) finish(null);
    };
    (host.querySelector('#dlg-x') as HTMLButtonElement).onclick = () => finish(null);
    (host.querySelector('#dlg-cancel') as HTMLButtonElement).onclick = () => finish(null);
    form.onsubmit = (e) => {
      e.preventDefault();
      const v = input.value.trim();
      finish(v ? v : null);
    };

    requestAnimationFrame(() => {
      input.focus();
      input.select();
    });
  });
}

export function openConfirmDialog(
  host: HTMLElement,
  opts: ConfirmDialogOptions,
): Promise<boolean> {
  return new Promise((resolve) => {
    const prevFocus = document.activeElement as HTMLElement | null;
    host.innerHTML = `
      <div class="modal-backdrop" role="presentation">
        <div class="modal modal-sm" role="dialog" aria-modal="true" aria-labelledby="cdlg-title">
          <div class="row" style="justify-content:space-between;margin-bottom:12px">
            <strong id="cdlg-title" style="font-size:15px">${escapeHtml(opts.title)}</strong>
            <button type="button" class="btn sm icon-btn" id="cdlg-x" aria-label="${escapeHtml(opts.cancelLabel)}">${icon('x', 15)}</button>
          </div>
          <p style="margin:0 0 16px;font-size:14px;color:var(--muted);line-height:1.5">${escapeHtml(opts.message)}</p>
          <div class="row" style="justify-content:flex-end">
            <button type="button" class="btn" id="cdlg-cancel">${escapeHtml(opts.cancelLabel)}</button>
            <button type="button" class="btn ${opts.danger ? 'danger' : 'primary'}" id="cdlg-ok">${escapeHtml(opts.confirmLabel)}</button>
          </div>
        </div>
      </div>
    `;

    const backdrop = host.querySelector('.modal-backdrop') as HTMLElement;
    const okBtn = host.querySelector('#cdlg-ok') as HTMLButtonElement;

    const finish = (accepted: boolean) => {
      window.removeEventListener('keydown', onKey, true);
      host.innerHTML = '';
      prevFocus?.focus?.();
      resolve(accepted);
    };

    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        finish(false);
      }
    };
    window.addEventListener('keydown', onKey, true);

    backdrop.onclick = (e) => {
      if (e.target === backdrop) finish(false);
    };
    (host.querySelector('#cdlg-x') as HTMLButtonElement).onclick = () => finish(false);
    (host.querySelector('#cdlg-cancel') as HTMLButtonElement).onclick = () => finish(false);
    okBtn.onclick = () => finish(true);

    requestAnimationFrame(() => okBtn.focus());
  });
}
