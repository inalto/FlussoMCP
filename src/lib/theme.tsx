import { useEffect, useSyncExternalStore } from "react";
import type { Theme } from "@/lib/api/types";

const STORAGE_KEY = "flusso.theme";
const media = window.matchMedia("(prefers-color-scheme: dark)");

function subscribeMedia(fn: () => void) {
  media.addEventListener("change", fn);
  return () => media.removeEventListener("change", fn);
}

/** Whether the OS prefers dark. */
export function useSystemDark(): boolean {
  return useSyncExternalStore(subscribeMedia, () => media.matches);
}

/** Resolved theme for a preference. */
export function useResolvedTheme(theme: Theme): "light" | "dark" {
  const systemDark = useSystemDark();
  return theme === "system" ? (systemDark ? "dark" : "light") : theme;
}

/** Last stored preference, used before settings arrive. */
export function storedTheme(): Theme {
  try {
    const t = localStorage.getItem(STORAGE_KEY);
    if (t === "light" || t === "dark" || t === "system") return t;
  } catch {
    /* storage unavailable */
  }
  return "system";
}

/** Applies the theme to <html> and remembers it for the next start (no flash). */
export function useApplyTheme(theme: Theme): "light" | "dark" {
  const resolved = useResolvedTheme(theme);
  useEffect(() => {
    document.documentElement.classList.toggle("dark", resolved === "dark");
    try {
      localStorage.setItem(STORAGE_KEY, theme);
    } catch {
      /* storage unavailable */
    }
  }, [resolved, theme]);
  return resolved;
}

/** Current resolved theme from the DOM (for components that only need to read it). */
export function useIsDark(): boolean {
  return useSyncExternalStore(
    (fn) => {
      const obs = new MutationObserver(fn);
      obs.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] });
      return () => obs.disconnect();
    },
    () => document.documentElement.classList.contains("dark"),
  );
}

export function nextTheme(theme: Theme): Theme {
  return theme === "system" ? "light" : theme === "light" ? "dark" : "system";
}
