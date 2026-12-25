/** Text that is always in the hidden field, so that Backspace has something to delete there. */
export const FIELD_START = '_ '.repeat(50);

const HANGUL = /[\u1100-\u11ff\u3130-\u318f\ua960-\ua97f\uac00-\ud7ff]$/;
/** Kana and Han: while composing, these stand for something that is not chosen yet. */
const CONVERTED = /[\u3040-\u30ff\u3400-\u9fff\uf900-\ufaff]/;
const NON_ASCII = /[^\0-\x7f]$/;

export interface TextOutput {
  type: (text: string) => void;
  backspace: (count: number) => void;
}

export interface MirrorOptions {
  /** Chinese and Japanese keyboards: letters are only typed on the PC once the word is chosen. */
  holdCompositions: boolean;
  /** Turns the curly quotes and long dashes of iOS back into what was typed. */
  plainPunctuation: boolean;
}

function commonPrefix(a: string, b: string): number {
  const n = Math.min(a.length, b.length);
  let i = 0;
  while (i < n && a[i] === b[i]) i++;
  // Never cut a character that consists of two units.
  if (i > 0 && /[\ud800-\udbff]/.test(a[i - 1])) i--;
  return i;
}

function characters(text: string): number {
  return Array.from(text).length;
}

/**
 * Types on the PC what happens in a text field of this device. Soft keyboards do not send keys: they
 * change text, also text from before (autocorrection, Korean syllables). So the field is compared
 * with what the PC has, and only the difference is typed.
 */
export class TextMirror {
  /** What is left of `FIELD_START` in the field. */
  private start = FIELD_START;
  /** The text in the field after `start`. */
  private text = '';
  /** The part of it that was typed on the PC. */
  private sent = '';

  constructor(
    private readonly out: TextOutput,
    private readonly opts: MirrorOptions,
  ) {}

  /** Call after the field was set back to `FIELD_START`. */
  reset(): void {
    this.start = FIELD_START;
    this.text = '';
    this.sent = '';
  }

  /** The text that was typed since the last reset. */
  get typed(): string {
    return this.text;
  }

  /** The end of it may still change, so the PC does not have it yet. */
  get hasPending(): boolean {
    return this.sent !== this.text;
  }

  /** The field is almost empty and should be set back. */
  get isWornOut(): boolean {
    return this.start.length < 20 || this.text.length > 400;
  }

  /** `composition` is the text that the keyboard is still working on, or null. */
  update(value: string, composition: string | null): void {
    const before = this.text;
    const start = commonPrefix(this.start, value);
    const deletedStart = start < this.start.length;
    this.start = value.slice(0, start);
    this.text = this.plain(value.slice(start));
    if (deletedStart && before === '' && this.text === '') this.out.backspace(1);
    this.send(this.text.slice(0, this.text.length - this.unfinished(composition)));
  }

  /** Whether the whole composition waits until the user has chosen a word. */
  isHeldBack(composition: string): boolean {
    return this.opts.holdCompositions || CONVERTED.test(composition);
  }

  /** Types what is still pending. */
  flush(): void {
    this.send(this.text);
  }

  private plain(text: string): string {
    if (!this.opts.plainPunctuation) return text;
    return text
      .replace(/[\u2018\u2019]/g, "'")
      .replace(/[\u201c\u201d]/g, '"')
      .replace(/\u2014/g, '--');
  }

  /** How many characters at the end may still change. */
  private unfinished(composition: string | null): number {
    if (composition && this.text.endsWith(composition)) {
      if (this.isHeldBack(composition)) return composition.length;
      if (NON_ASCII.test(this.text)) return 1;
    }
    // Korean syllables grow letter by letter. iOS replaces them without a composition.
    return HANGUL.test(this.text) ? 1 : 0;
  }

  /** `ready` is the beginning of `text` that will not change any more. */
  private send(ready: string): void {
    const keep = commonPrefix(this.sent, this.text);
    if (keep === this.text.length) {
      // Only something at the end was deleted.
      this.removeAfter(keep);
      return;
    }
    // Wait until the replacement is known too, so that nothing vanishes in between.
    if (keep >= ready.length) return;
    this.removeAfter(keep);
    this.out.type(ready.slice(keep));
    this.sent = ready;
  }

  private removeAfter(length: number): void {
    const removed = this.sent.slice(length);
    if (removed) this.out.backspace(characters(removed));
    this.sent = this.sent.slice(0, length);
  }
}
