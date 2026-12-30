import type { Accent, Density, Theme } from "./api";

let systemThemeListener: (() => void) | null = null;

function darkMediaQuery(): MediaQueryList | null {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return null;
  }
  return window.matchMedia("(prefers-color-scheme: dark)");
}

export function applyTheme(theme: Theme): void {
  const root = document.documentElement;
  const mq = darkMediaQuery();

  const resolve = () => {
    root.dataset.theme = theme === "system" ? "system" : theme;
  };

  resolve();

  if (systemThemeListener) {
    systemThemeListener();
    systemThemeListener = null;
  }

  if (theme === "system" && mq && typeof mq.addEventListener === "function") {
    const onChange = () => resolve();
    mq.addEventListener("change", onChange);
    systemThemeListener = () => mq.removeEventListener("change", onChange);
  }
}

export function applyDensity(density: Density): void {
  document.documentElement.dataset.density = density;
}

export function applyAccent(accent: Accent): void {
  const root = document.documentElement;
  if (accent === "system") {
    delete root.dataset.accent;
  } else {
    root.dataset.accent = accent;
  }
}
