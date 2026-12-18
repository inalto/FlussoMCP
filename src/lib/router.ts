/**
 * Tiny hash router: `#/queue`, `#/keys?new=1`. No dependencies, survives reloads.
 */
import { useSyncExternalStore } from "react";

export const PAGES = ["queue", "activity", "mail", "folders", "telegram", "tools", "guidelines", "tags", "keys", "settings"] as const;
export type PageId = (typeof PAGES)[number];

export interface Route {
  page: PageId;
  params: URLSearchParams;
}

function parse(hash: string): Route {
  const clean = hash.replace(/^#\/?/, "");
  const [path, query = ""] = clean.split("?");
  const page = (PAGES as readonly string[]).includes(path) ? (path as PageId) : "queue";
  return { page, params: new URLSearchParams(query) };
}

let current = parse(window.location.hash);
const subscribers = new Set<() => void>();

window.addEventListener("hashchange", () => {
  current = parse(window.location.hash);
  subscribers.forEach((fn) => fn());
});

function subscribe(fn: () => void) {
  subscribers.add(fn);
  return () => subscribers.delete(fn);
}

export function useRoute(): Route {
  return useSyncExternalStore(subscribe, () => current);
}

/** Go to a page, optionally with query params (`navigate("keys", { new: "1" })`). */
export function navigate(page: PageId, params?: Record<string, string>): void {
  const query = params ? new URLSearchParams(params).toString() : "";
  const target = `#/${page}${query ? `?${query}` : ""}`;
  if (window.location.hash !== target) window.location.hash = target;
}
