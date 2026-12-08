import { escapeHtml } from './api';
import { icon, IconName } from './icons';

export type ToastKind = 'info' | 'success' | 'warn' | 'error';

const KIND_ICON: Record<ToastKind, IconName> = {
  info: 'info',
  success: 'check',
  warn: 'alert',
  error: 'alert',
};

function ensureToastRoot(): HTMLElement {
  let root = document.getElementById('toast-root');
  if (!root) {
    root = document.createElement('div');
    root.id = 'toast-root';
    root.className = 'toast-stack';
    root.setAttribute('aria-live', 'polite');
    root.setAttribute('aria-atomic', 'false');
    document.body.appendChild(root);
  }
  return root;
}

export function showToast(message: string, kind: ToastKind = 'info'): void {
  const root = ensureToastRoot();
  const item = document.createElement('div');
  item.className = `toast-item toast-${kind}`;
  item.setAttribute('role', 'status');
  item.innerHTML = `
    <span class="toast-icon">${icon(KIND_ICON[kind], 16)}</span>
    <span class="toast-msg">${escapeHtml(message)}</span>
  `;
  root.appendChild(item);

  // Limit visible stack to 4 items
  while (root.children.length > 4) {
    root.firstElementChild?.remove();
  }

  requestAnimationFrame(() => {
    item.classList.add('is-shown');
  });

  window.setTimeout(() => {
    item.classList.remove('is-shown');
    item.classList.add('is-leaving');
    window.setTimeout(() => item.remove(), 260);
  }, 3500);
}
