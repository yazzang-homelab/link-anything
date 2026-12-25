import { escapeHtml } from './api';
import { icon, IconName } from './icons';

export type ToastKind = 'info' | 'success' | 'warn' | 'error';

export interface ToastAction {
  label: string;
  run: () => void;
}

const KIND_ICON: Record<ToastKind, IconName> = {
  info: 'info',
  success: 'check',
  warn: 'alert',
  error: 'alert',
};

const MAX_TOASTS = 4;
const SHOW_MS = 3500;
/** Problems and offers need more time to read. */
const SHOW_LONG_MS = 7000;

let root: HTMLElement | null = null;
let latest: { text: string; item: HTMLElement; restart: () => void } | null = null;

function toastRoot(): HTMLElement {
  if (!root) {
    root = document.createElement('div');
    root.id = 'toast-root';
    root.className = 'toast-stack';
    root.setAttribute('aria-live', 'polite');
    root.setAttribute('aria-atomic', 'false');
  }
  // In full screen the browser only draws what is inside of that element.
  const parent = document.fullscreenElement ?? document.body;
  if (root.parentElement !== parent) parent.appendChild(root);
  return root;
}

export function showToast(message: string, kind: ToastKind = 'info', action?: ToastAction): void {
  const stack = toastRoot();
  if (latest?.text === message && latest.item.isConnected && !action) {
    latest.restart();
    return;
  }

  const item = document.createElement('div');
  item.className = `toast-item toast-${kind}`;
  item.innerHTML = `
    <span class="toast-icon">${icon(KIND_ICON[kind], 16)}</span>
    <span class="toast-msg">${escapeHtml(message)}</span>
    ${action ? `<button type="button" class="btn sm toast-action">${escapeHtml(action.label)}</button>` : ''}
  `;

  let timer = 0;
  const hide = () => {
    window.clearTimeout(timer);
    item.classList.remove('is-shown');
    item.classList.add('is-leaving');
    window.setTimeout(() => item.remove(), 260);
  };
  const restart = () => {
    window.clearTimeout(timer);
    timer = window.setTimeout(hide, action || kind === 'error' ? SHOW_LONG_MS : SHOW_MS);
  };
  if (action) {
    item.querySelector<HTMLButtonElement>('.toast-action')!.onclick = () => {
      hide();
      action.run();
    };
  }

  stack.appendChild(item);
  while (stack.children.length > MAX_TOASTS) {
    stack.firstElementChild?.remove();
  }
  latest = { text: message, item, restart };
  restart();
  requestAnimationFrame(() => item.classList.add('is-shown'));
}
