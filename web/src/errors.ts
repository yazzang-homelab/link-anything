import { ApiError } from './api';
import { fill, Translations } from './i18n';

/** What went wrong, for people. */
export function describeError(tr: Translations, err: unknown): string {
  if (err instanceof ApiError) {
    if (err.status === 0) return tr.errNetwork;
    if (err.status === 403) return tr.errNotAllowed;
  }
  return fill(tr.errGeneric, { error: err instanceof Error ? err.message : String(err) });
}
