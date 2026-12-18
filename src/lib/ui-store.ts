import { useSyncExternalStore } from "react";

/** Tiny global UI state (overlays) shared by the shell, palette and pages. */
interface UiState {
  paletteOpen: boolean;
  shortcutsOpen: boolean;
  /** The update dialog (opened by the sidebar affordance, the tray, the palette, Settings). */
  updateOpen: boolean;
}

let state: UiState = { paletteOpen: false, shortcutsOpen: false, updateOpen: false };
const subs = new Set<() => void>();

export function setUi(patch: Partial<UiState>): void {
  state = { ...state, ...patch };
  subs.forEach((fn) => fn());
}

export function useUi<K extends keyof UiState>(key: K): UiState[K] {
  return useSyncExternalStore(
    (fn) => {
      subs.add(fn);
      return () => subs.delete(fn);
    },
    () => state[key],
  );
}
