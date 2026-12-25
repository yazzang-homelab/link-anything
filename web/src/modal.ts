import { escapeHtml } from './api';
import { onBack } from './back';
import { icon } from './icons';

export interface ModalOptions {
  title: string;
  /** HTML of the content. Anything that does not come from this app must be escaped already. */
  body: string;
  closeLabel: string;
  wide?: boolean;
  /** Runs once, however the dialog is closed. */
  onClose?: () => void;
}

export interface Modal {
  /** The dialog itself, for finding elements of `body`. */
  el: HTMLElement;
  close: () => void;
}

const FOCUSABLE =
  'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), a[href], video[controls], iframe';

/** Shows a dialog that keeps the keyboard focus inside until it is closed. */
export function openModal(host: HTMLElement, opts: ModalOptions): Modal {
  const prevFocus = document.activeElement as HTMLElement | null;
  const backdrop = document.createElement('div');
  backdrop.className = 'modal-backdrop';
  backdrop.innerHTML = `
    <div class="modal ${opts.wide ? '' : 'modal-sm'}" role="dialog" aria-modal="true" aria-labelledby="modal-title" tabindex="-1">
      <div class="modal-head">
        <h2 id="modal-title">${escapeHtml(opts.title)}</h2>
        <button type="button" class="btn icon-btn" data-close aria-label="${escapeHtml(opts.closeLabel)}">${icon('x', 16)}</button>
      </div>
      ${opts.body}
    </div>
  `;
  const el = backdrop.querySelector('.modal') as HTMLElement;

  let open = true;
  const close = () => {
    if (!open) return;
    open = false;
    window.removeEventListener('keydown', onKey, true);
    forgetBack();
    backdrop.remove();
    if (prevFocus?.isConnected) prevFocus.focus({ preventScroll: true });
    opts.onClose?.();
  };

  const onKey = (e: KeyboardEvent) => {
    // Only the dialog on top reacts.
    if (host.lastElementChild !== backdrop) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      close();
      return;
    }
    if (e.key !== 'Tab') return;
    const items = Array.from(el.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
      (item) => item.offsetParent !== null,
    );
    if (items.length === 0) return;
    const first = items[0];
    const last = items[items.length - 1];
    const inside = el.contains(document.activeElement) && document.activeElement !== el;
    if (e.shiftKey ? !inside || document.activeElement === first : !inside || document.activeElement === last) {
      e.preventDefault();
      (e.shiftKey ? last : first).focus();
    }
  };
  window.addEventListener('keydown', onKey, true);
  const forgetBack = onBack(() => {
    close();
    return true;
  });

  backdrop.addEventListener('mousedown', (e) => {
    if (e.target === backdrop) close();
  });
  el.querySelector<HTMLElement>('[data-close]')!.onclick = close;
  host.appendChild(backdrop);
  el.focus({ preventScroll: true });
  return { el, close };
}

export interface TextDialogOptions {
  title: string;
  label?: string;
  placeholder?: string;
  initialValue?: string;
  confirmLabel: string;
  cancelLabel: string;
  /** Does the work. The dialog stays open and shows the returned text when it did not succeed. */
  submit?: (value: string) => Promise<string | null> | string | null;
}

/** Asks for one line of text; null when the user cancels. */
export function openTextDialog(host: HTMLElement, opts: TextDialogOptions): Promise<string | null> {
  return new Promise((resolve) => {
    let result: string | null = null;
    const modal = openModal(host, {
      title: opts.title,
      closeLabel: opts.cancelLabel,
      onClose: () => resolve(result),
      body: `
        <form>
          <div class="field">
            ${opts.label ? `<label for="dlg-input">${escapeHtml(opts.label)}</label>` : ''}
            <input type="text" id="dlg-input" value="${escapeHtml(opts.initialValue)}" placeholder="${escapeHtml(opts.placeholder)}" autocomplete="off" autocapitalize="off" spellcheck="false" aria-describedby="dlg-error">
            <p class="field-error" id="dlg-error" role="alert"></p>
          </div>
          <div class="modal-actions">
            <button type="button" class="btn" data-cancel>${escapeHtml(opts.cancelLabel)}</button>
            <button type="submit" class="btn primary">${escapeHtml(opts.confirmLabel)}</button>
          </div>
        </form>
      `,
    });
    const input = modal.el.querySelector('#dlg-input') as HTMLInputElement;
    const error = modal.el.querySelector('#dlg-error') as HTMLElement;
    const submitBtn = modal.el.querySelector('[type=submit]') as HTMLButtonElement;
    modal.el.querySelector<HTMLElement>('[data-cancel]')!.onclick = modal.close;
    modal.el.querySelector('form')!.onsubmit = async (e) => {
      e.preventDefault();
      const value = input.value.trim();
      if (!value || submitBtn.disabled) return;
      submitBtn.disabled = true;
      const problem = (await opts.submit?.(value)) ?? null;
      submitBtn.disabled = false;
      if (problem) {
        error.textContent = problem;
        input.setAttribute('aria-invalid', 'true');
        input.focus();
        return;
      }
      result = value;
      modal.close();
    };
    input.focus();
    // Renaming a file usually keeps the part after the dot.
    const dot = input.value.lastIndexOf('.');
    input.setSelectionRange(0, dot > 0 ? dot : input.value.length);
  });
}

export interface ConfirmDialogOptions {
  title: string;
  message: string;
  confirmLabel: string;
  cancelLabel: string;
  danger?: boolean;
}

export function openConfirmDialog(host: HTMLElement, opts: ConfirmDialogOptions): Promise<boolean> {
  return new Promise((resolve) => {
    let accepted = false;
    const modal = openModal(host, {
      title: opts.title,
      closeLabel: opts.cancelLabel,
      onClose: () => resolve(accepted),
      body: `
        <p class="modal-text">${escapeHtml(opts.message)}</p>
        <div class="modal-actions">
          <button type="button" class="btn" data-cancel>${escapeHtml(opts.cancelLabel)}</button>
          <button type="button" class="btn ${opts.danger ? 'danger' : 'primary'}" data-ok>${escapeHtml(opts.confirmLabel)}</button>
        </div>
      `,
    });
    const cancel = modal.el.querySelector('[data-cancel]') as HTMLButtonElement;
    const ok = modal.el.querySelector('[data-ok]') as HTMLButtonElement;
    cancel.onclick = modal.close;
    ok.onclick = () => {
      accepted = true;
      modal.close();
    };
    // Enter must not delete anything by accident.
    (opts.danger ? cancel : ok).focus();
  });
}
