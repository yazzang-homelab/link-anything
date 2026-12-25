import { ApiError, apiFetch, escapeHtml } from '../api';
import { copyText } from '../clipboard';
import { describeError } from '../errors';
import type { Translations } from '../i18n';
import { icon } from '../icons';
import { openModal } from '../modal';
import { MAX_CLIPBOARD_BYTES } from '../rtc';

/** Sends text to the clipboard of the PC and shows what is on it. Works without HTTPS. */
export function openClipboardDialog(host: HTMLElement, tr: Translations): void {
  const modal = openModal(host, {
    title: tr.clipboardTitle,
    closeLabel: tr.close,
    body: `
      <p class="modal-text">${escapeHtml(tr.clipboardNote)}</p>
      <div class="field">
        <textarea id="clip-text" rows="5" placeholder="${escapeHtml(tr.clipboardPlaceholder)}" aria-label="${escapeHtml(tr.clipboardPlaceholder)}" aria-describedby="clip-result"></textarea>
        <p class="field-result" id="clip-result" role="status"></p>
      </div>
      <div class="modal-actions">
        <button type="button" class="btn" id="clip-copy">${icon('copy', 15)} ${escapeHtml(tr.clipboardCopyHere)}</button>
        <button type="button" class="btn" id="clip-get">${icon('download', 15)} ${escapeHtml(tr.clipboardFetch)}</button>
        <button type="button" class="btn primary" id="clip-send">${icon('upload', 15)} ${escapeHtml(tr.clipboardSend)}</button>
      </div>
    `,
  });
  const $ = <T extends HTMLElement>(id: string) => modal.el.querySelector<T>(`#${id}`)!;
  const area = $<HTMLTextAreaElement>('clip-text');
  const result = $('clip-result');
  const buttons = [$<HTMLButtonElement>('clip-get'), $<HTMLButtonElement>('clip-send')];

  const report = (text: string, ok: boolean) => {
    result.textContent = text;
    result.classList.toggle('is-error', !ok);
  };
  const run = async (work: () => Promise<string>) => {
    buttons.forEach((b) => (b.disabled = true));
    try {
      report(await work(), true);
    } catch (err) {
      const off = err instanceof ApiError && err.status === 403;
      report(off ? tr.clipboardOff : describeError(tr, err), false);
    }
    buttons.forEach((b) => (b.disabled = false));
  };

  $('clip-get').onclick = () =>
    void run(async () => {
      const { text } = await apiFetch<{ text: string }>('/api/remote/clipboard');
      if (!text) return tr.clipboardEmpty;
      area.value = text;
      return tr.clipboardFetched;
    });
  $('clip-send').onclick = () => {
    const text = area.value;
    if (!text) {
      area.focus();
      return;
    }
    if (new TextEncoder().encode(text).byteLength > MAX_CLIPBOARD_BYTES) {
      report(tr.clipboardTooLong, false);
      return;
    }
    void run(async () => {
      await apiFetch('/api/remote/clipboard', { method: 'POST', body: JSON.stringify({ text }) });
      return tr.clipboardSent;
    });
  };
  $('clip-copy').onclick = async () => {
    if (!area.value) return;
    const copied = await copyText(area.value);
    report(copied ? tr.copied : tr.copyFailed, copied);
    if (!copied) area.select();
  };
  area.focus();
}
