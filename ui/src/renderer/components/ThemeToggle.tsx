import { useState } from 'react';
import { applyTheme, loadTheme, nextTheme, ThemeChoice } from '../theme';

const LABEL: Record<ThemeChoice, string> = {
  system: 'Theme: System',
  light: 'Theme: Light',
  dark: 'Theme: Dark',
};

/** Header button: follow the OS, or force light or dark. */
export function ThemeToggle() {
  const [choice, setChoice] = useState<ThemeChoice>(loadTheme);
  return (
    <button
      className="theme-toggle"
      title="Cycle the colour theme: follow the system, light, or dark"
      onClick={() => {
        const next = nextTheme(choice);
        applyTheme(next);
        setChoice(next);
      }}
    >
      {LABEL[choice]}
    </button>
  );
}
