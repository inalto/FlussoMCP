import { useEffect, useRef, useState, useSyncExternalStore } from "react";

/** Current time, refreshed every `intervalMs` (shared timers per interval). */
interface Clock {
  now: number;
  subs: Set<() => void>;
  timer: number | null;
  subscribe: (fn: () => void) => () => void;
  get: () => number;
}
const clocks = new Map<number, Clock>();

function clockFor(intervalMs: number): Clock {
  const existing = clocks.get(intervalMs);
  if (existing) return existing;
  const c: Clock = {
    now: Date.now(),
    subs: new Set(),
    timer: null,
    // Stable functions: useSyncExternalStore must not resubscribe on every render.
    subscribe: (fn) => {
      c.subs.add(fn);
      if (c.timer === null) {
        const tick = () => {
          c.now = Date.now();
          c.subs.forEach((s) => s());
        };
        c.timer = window.setInterval(tick, intervalMs);
        // Refresh a clock that slept while unused (async: never inside the subscribe call).
        if (Date.now() - c.now > intervalMs) window.setTimeout(tick, 0);
      }
      return () => {
        c.subs.delete(fn);
        if (c.subs.size === 0 && c.timer !== null) {
          window.clearInterval(c.timer);
          c.timer = null;
        }
      };
    },
    get: () => c.now,
  };
  clocks.set(intervalMs, c);
  return c;
}

export function useNow(intervalMs = 15_000): number {
  const c = clockFor(intervalMs);
  return useSyncExternalStore(c.subscribe, c.get);
}

/** Debounced copy of a value. */
export function useDebounced<T>(value: T, delayMs = 250): T {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const t = window.setTimeout(() => setDebounced(value), delayMs);
    return () => window.clearTimeout(t);
  }, [value, delayMs]);
  return debounced;
}

/** Window width bucket for responsive behaviour inside the desktop window. */
export function useMediaQuery(query: string): boolean {
  const mql = useRef<MediaQueryList | null>(null);
  if (mql.current === null || mql.current.media !== query) mql.current = window.matchMedia(query);
  const m = mql.current;
  return useSyncExternalStore(
    (fn) => {
      m.addEventListener("change", fn);
      return () => m.removeEventListener("change", fn);
    },
    () => m.matches,
  );
}

/** Persisted UI preference in localStorage (not part of backend settings). */
export function useLocalPref<T>(key: string, initial: T): [T, (v: T) => void] {
  const [value, setValue] = useState<T>(() => {
    try {
      const raw = localStorage.getItem(`flusso.ui.${key}`);
      return raw === null ? initial : (JSON.parse(raw) as T);
    } catch {
      return initial;
    }
  });
  const set = (v: T) => {
    setValue(v);
    try {
      localStorage.setItem(`flusso.ui.${key}`, JSON.stringify(v));
    } catch {
      /* storage unavailable */
    }
  };
  return [value, set];
}

export const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);

/** True when keyboard focus is in a text field (global shortcuts must not fire). */
export function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  const tag = target.tagName;
  if (tag === "TEXTAREA" || tag === "SELECT") return true;
  if (tag === "INPUT") {
    const type = (target as HTMLInputElement).type;
    return !["checkbox", "radio", "button", "submit", "range", "color"].includes(type);
  }
  return false;
}

/**
 * Open overlays that own the keyboard: dialogs, alert dialogs, the palette, and also open Select
 * listboxes and dropdown menus, whose typeahead lets plain letters through to the window.
 * (The queue list itself is a listbox too, but without `data-state`.)
 */
export const OPEN_OVERLAY_SELECTOR = ["dialog", "alertdialog", "listbox", "menu"].map((r) => `[role="${r}"][data-state="open"]`).join(", ");

/** True when a modal or popup (dialog, palette, open select or menu) is open: page shortcuts pause. */
export function isModalOpen(root: Pick<ParentNode, "querySelector"> = document): boolean {
  return !!root.querySelector(OPEN_OVERLAY_SELECTOR);
}

/** True when the key event comes from inside a dialog, listbox popup or menu (open or closing). */
function isInsideOverlay(target: EventTarget | null): boolean {
  return target instanceof Element && !!target.closest('[role="dialog"], [role="alertdialog"], [role="menu"], [data-radix-popper-content-wrapper]');
}

export interface HotkeyOptions {
  /** Fire even while typing in a field (e.g. Ctrl+K). */
  allowInInputs?: boolean;
  /** Fire even while a dialog is open. */
  allowInModals?: boolean;
  enabled?: boolean;
}

/**
 * Keyboard shortcut. `combo` examples: "j", "shift+a", "mod+k" (Ctrl or Cmd), "?", "escape".
 */
export function useHotkey(combo: string | string[], handler: (e: KeyboardEvent) => void, options: HotkeyOptions = {}): void {
  const ref = useRef(handler);
  useEffect(() => {
    ref.current = handler;
  });
  const combos = Array.isArray(combo) ? combo : [combo];
  const key = combos.join("|");
  const { allowInInputs = false, allowInModals = false, enabled = true } = options;
  useEffect(() => {
    if (!enabled) return;
    const parsed = key.split("|").map(parseCombo);
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.isComposing) return;
      if (!allowInInputs && isTypingTarget(e.target)) return;
      if (!allowInModals && (isModalOpen() || isInsideOverlay(e.target))) return;
      if (parsed.some((p) => matches(p, e))) {
        e.preventDefault();
        ref.current(e);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [key, allowInInputs, allowInModals, enabled]);
}

interface ParsedCombo {
  key: string;
  mod: boolean;
  shift: boolean | null;
  alt: boolean;
}

function parseCombo(combo: string): ParsedCombo {
  const parts = combo.toLowerCase().split("+");
  const key = parts[parts.length - 1];
  return {
    key,
    mod: parts.includes("mod"),
    // Symbols like "?" already imply shift on most layouts: ignore shift for them.
    shift: parts.includes("shift") ? true : /^[a-z0-9]$/.test(key) || key.length > 1 ? false : null,
    alt: parts.includes("alt"),
  };
}

function matches(p: ParsedCombo, e: KeyboardEvent): boolean {
  const mod = isMac ? e.metaKey : e.ctrlKey;
  if (p.mod !== mod) return false;
  if (!p.mod && (e.ctrlKey || e.metaKey)) return false;
  if (p.alt !== e.altKey) return false;
  if (p.shift !== null && p.shift !== e.shiftKey) return false;
  return e.key.toLowerCase() === p.key;
}
