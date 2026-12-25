export type Theme = 'auto' | 'dark' | 'light';

const lightScheme = window.matchMedia('(prefers-color-scheme: light)');

export function savedTheme(): Theme {
  const saved = localStorage.getItem('link_theme');
  return saved === 'dark' || saved === 'light' ? saved : 'auto';
}

export function isDarkTheme(): boolean {
  const theme = savedTheme();
  return theme === 'auto' ? !lightScheme.matches : theme === 'dark';
}

export function applyTheme(theme: Theme): void {
  localStorage.setItem('link_theme', theme);
  showTheme();
}

export function toggleTheme(): void {
  applyTheme(isDarkTheme() ? 'light' : 'dark');
}

/** Applies the saved theme to the page and to the bars of the phone. */
function showTheme(): void {
  document.documentElement.dataset.theme = savedTheme();
  const bar = getComputedStyle(document.documentElement).getPropertyValue('--bg').trim();
  if (bar) document.querySelector('meta[name="theme-color"]')?.setAttribute('content', bar);
}

export function initTheme(): void {
  showTheme();
  lightScheme.addEventListener('change', showTheme);
}
