import { ApiError, apiFetch, baseName, errorMessageFrom, getSavedToken } from './api';
import { describeError } from './errors';
import { fill, Translations } from './i18n';
import { showToast } from './toast';

export interface UploadProgress {
  name: string;
  /** Position in the queue, from 1. */
  number: number;
  total: number;
  percent: number;
}

interface Job {
  file: File;
  dir: string;
}

const askBeforeLeaving = (e: BeforeUnloadEvent) => e.preventDefault();

/** Sends files to the PC one after the other, also while another tab of the app is open. */
class Uploads {
  progress: UploadProgress | null = null;
  onProgress: (progress: UploadProgress | null) => void = () => {};
  /** Some files have arrived: the folder shows more than before. */
  onSaved: () => void = () => {};

  private jobs: Job[] = [];
  private xhr: XMLHttpRequest | null = null;
  private running = false;
  private cancelled = false;

  add(files: File[], dir: string, tr: Translations): void {
    this.jobs.push(...files.map((file) => ({ file, dir })));
    if (!this.running) void this.run(tr);
  }

  cancel(): void {
    this.cancelled = true;
    this.jobs = [];
    this.xhr?.abort();
  }

  private async run(tr: Translations): Promise<void> {
    this.running = true;
    this.cancelled = false;
    window.addEventListener('beforeunload', askBeforeLeaving);
    const saved: string[] = [];
    const renamed: string[] = [];
    const failed: string[] = [];
    let error = '';

    for (let job = this.jobs.shift(); job; job = this.jobs.shift()) {
      const { name } = job.file;
      const show = (percent: number) => {
        const number = saved.length + failed.length + 1;
        this.show({ name, number, total: number + this.jobs.length, percent });
      };
      show(0);
      try {
        const finalName = await this.send(job, show);
        saved.push(finalName);
        // The same name can be written with composed or decomposed letters.
        if (finalName.normalize() !== name.normalize()) renamed.push(finalName);
      } catch (err) {
        if (this.cancelled) break;
        failed.push(name);
        error = describeError(tr, err);
        if (err instanceof ApiError && [0, 401, 403].includes(err.status)) {
          // The other files would fail for the same reason.
          failed.push(...this.jobs.map((j) => j.file.name));
          this.jobs = [];
          // Lets the app handle a login that is no longer valid.
          if (err.status === 401) void apiFetch('/api/host').catch(() => {});
        }
      }
    }

    this.running = false;
    window.removeEventListener('beforeunload', askBeforeLeaving);
    this.show(null);
    if (saved.length > 0) this.onSaved();
    if (this.cancelled) showToast(tr.uploadCancelled, 'info');
    if (saved.length > 1) {
      showToast(fill(tr.uploadDoneMany, { n: saved.length }), 'success');
    } else if (saved.length === 1 && renamed.length === 0) {
      showToast(fill(tr.uploadDone, { name: saved[0] }), 'success');
    }
    renamed.slice(0, 2).forEach((name) => showToast(fill(tr.uploadRenamed, { name }), 'info'));
    if (failed.length === 1) {
      showToast(fill(tr.uploadFailed, { name: failed[0], error }), 'error');
    } else if (failed.length > 1) {
      showToast(fill(tr.uploadFailedMany, { n: failed.length, error }), 'error');
    }
  }

  private show(progress: UploadProgress | null): void {
    this.progress = progress;
    this.onProgress(progress);
  }

  /** Resolves with the name that the file has on the PC. */
  private send({ file, dir }: Job, onPercent: (percent: number) => void): Promise<string> {
    return new Promise((resolve, reject) => {
      // `fetch` cannot tell how much was sent.
      const xhr = new XMLHttpRequest();
      this.xhr = xhr;
      xhr.open('POST', `/api/files/upload?dir=${encodeURIComponent(dir)}&on_conflict=rename`);
      const token = getSavedToken();
      if (token) xhr.setRequestHeader('Authorization', `Bearer ${token}`);
      xhr.upload.onprogress = (e) => {
        if (e.lengthComputable) onPercent(Math.floor((e.loaded / e.total) * 100));
      };
      xhr.onload = () => {
        if (xhr.status < 200 || xhr.status >= 300) {
          reject(new ApiError(xhr.status, errorMessageFrom(xhr.responseText, xhr.status)));
          return;
        }
        resolve(baseName(savedPath(xhr.responseText) ?? file.name));
      };
      xhr.onerror = () => reject(new ApiError(0, 'The PC did not answer'));
      xhr.onabort = () => reject(new Error('Cancelled'));
      const form = new FormData();
      form.append('file', file, file.name);
      xhr.send(form);
    });
  }
}

function savedPath(body: string): string | undefined {
  try {
    return (JSON.parse(body) as { uploaded?: string[] }).uploaded?.[0];
  } catch {
    return undefined;
  }
}

export const uploads = new Uploads();
