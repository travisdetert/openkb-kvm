// Theme choice: follow the OS, or force light or dark (CLAUDE.md theming rule).
//
// The toggle stamps `data-theme` on <html>, which beats the OS preference in
// both directions (styles.css); "system" removes it so prefers-color-scheme
// decides. The choice is a per-viewer convenience, kept in localStorage —
// wrapped, since storage can be unavailable.

export type ThemeChoice = 'system' | 'light' | 'dark';

const KEY = 'okb.theme';
const ORDER: ThemeChoice[] = ['system', 'light', 'dark'];

/** The next choice when the toggle is clicked. */
export function nextTheme(current: ThemeChoice): ThemeChoice {
  return ORDER[(ORDER.indexOf(current) + 1) % ORDER.length];
}

/** The `data-theme` value for a choice, or null to follow the OS. */
export function themeAttribute(choice: ThemeChoice): 'light' | 'dark' | null {
  return choice === 'system' ? null : choice;
}

export function loadTheme(): ThemeChoice {
  try {
    const v = localStorage.getItem(KEY);
    return v === 'light' || v === 'dark' ? v : 'system';
  } catch {
    return 'system';
  }
}

export function applyTheme(choice: ThemeChoice): void {
  const attr = themeAttribute(choice);
  if (attr) document.documentElement.setAttribute('data-theme', attr);
  else document.documentElement.removeAttribute('data-theme');
  try {
    localStorage.setItem(KEY, choice);
  } catch {
    // Storage unavailable: the choice lasts for this session only.
  }
}
