import { escapeHtml } from '../api';
import type { Translations } from '../i18n';
import { icon } from '../icons';
import type { InputMode } from '../input';
import { openModal } from '../modal';

const SEEN_KEY = 'link_guide_seen';

const FINGER = 'fill="currentColor" stroke="none"';
const DRAWINGS = {
  move: `<circle cx="14" cy="24" r="6" ${FINGER}/><path d="M26 24h14m-5-5 5 5-5 5"/>`,
  tap: `<circle cx="24" cy="24" r="6" ${FINGER}/><circle cx="24" cy="24" r="12"/>`,
  twoTap: `<circle cx="15" cy="24" r="5" ${FINGER}/><circle cx="33" cy="24" r="5" ${FINGER}/><circle cx="15" cy="24" r="9"/><circle cx="33" cy="24" r="9"/>`,
  scroll: `<circle cx="15" cy="24" r="5" ${FINGER}/><circle cx="27" cy="24" r="5" ${FINGER}/><path d="M39 12v24m-4-20 4-4 4 4m-8 16 4 4 4-4"/>`,
  hold: `<circle cx="14" cy="24" r="6" ${FINGER}/><circle cx="14" cy="24" r="10" stroke-dasharray="4 3"/><path d="M28 24h13m-5-5 5 5-5 5"/>`,
  pinch: `<circle cx="17" cy="31" r="5" ${FINGER}/><circle cx="31" cy="17" r="5" ${FINGER}/><path d="M12 36l-5 5m0-6v6h6M36 12l5-5m-6 0h6v6"/>`,
};

export function guideWasSeen(): boolean {
  return localStorage.getItem(SEEN_KEY) === '1';
}

/** Shows what the fingers do on the picture of the PC. */
export function openGuide(host: HTMLElement, tr: Translations, mode: InputMode): void {
  const direct = mode === 'direct';
  const rows: Array<[keyof typeof DRAWINGS, string, string]> = [
    ...(direct ? [] : [['move', tr.guideMove, tr.guideMoveDo] as ['move', string, string]]),
    ['tap', tr.guideTap, direct ? tr.guideTouchDo : tr.guideTapDo],
    ['twoTap', tr.guideTwoTap, tr.guideTwoTapDo],
    ['scroll', tr.guideScroll, tr.guideScrollDo],
    ['hold', tr.guideHold, tr.guideHoldDo],
    ['pinch', tr.guidePinch, tr.guidePinchDo],
  ];
  const modal = openModal(host, {
    title: tr.guideTitle,
    closeLabel: tr.close,
    onClose: () => localStorage.setItem(SEEN_KEY, '1'),
    body: `
      <ul class="guide-list">
        ${rows
          .map(
            ([drawing, gesture, effect]) => `
              <li>
                <svg viewBox="0 0 48 48" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${DRAWINGS[drawing]}</svg>
                <span><strong>${escapeHtml(gesture)}</strong><small>${escapeHtml(effect)}</small></span>
              </li>`,
          )
          .join('')}
      </ul>
      <p class="modal-text">${escapeHtml(tr.guideNote)}</p>
      <div class="modal-actions">
        <button type="button" class="btn primary" data-done>${icon('check', 16)} ${escapeHtml(tr.guideDone)}</button>
      </div>
    `,
  });
  const done = modal.el.querySelector<HTMLButtonElement>('[data-done]')!;
  done.onclick = modal.close;
  done.focus({ preventScroll: true });
}
