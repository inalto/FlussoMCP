import { isTauri } from "@/lib/api";

/** Copy text to the clipboard (Tauri plugin inside the app, Web API in the browser). */
export async function copyText(text: string): Promise<void> {
  if (isTauri) {
    try {
      const { writeText } = await import("@tauri-apps/plugin-clipboard-manager");
      await writeText(text);
      return;
    } catch {
      // Plugin not available: fall back to the web API below.
    }
  }
  await navigator.clipboard.writeText(text);
}

/** Open a URL in the system browser (Tauri opener) or a new tab. */
export async function openExternal(url: string): Promise<void> {
  if (isTauri) {
    try {
      const { openUrl } = await import("@tauri-apps/plugin-opener");
      await openUrl(url);
      return;
    } catch {
      // fall through
    }
  }
  window.open(url, "_blank", "noopener,noreferrer");
}
