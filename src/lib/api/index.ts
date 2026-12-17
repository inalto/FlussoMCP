/**
 * The only door between the UI and the backend.
 *
 * Inside Tauri, `invoke` / `listen` call the real commands and events. In a plain browser
 * (`npm run dev`), the same functions are served by an in-memory mock (./mock.ts) with
 * realistic data, so every screen can be developed and checked without the backend.
 */
import type { ApiError } from "./types";
import type { AppEvents, CommandArgs, CommandName, CommandResult, EventName, EventPayload } from "./commands";

export type * from "./types";
export type * from "./commands";

export const isTauri: boolean = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
/** True when the in-memory mock serves the commands. */
export const isMock = !isTauri;

/** Error thrown by `invoke`: always has `code` and a human `message`. */
export class FlussoApiError extends Error implements ApiError {
  readonly code: ApiError["code"];
  constructor(code: ApiError["code"], message: string) {
    super(message);
    this.name = "FlussoApiError";
    this.code = code;
  }
}

export function isApiError(e: unknown): e is ApiError {
  return typeof e === "object" && e !== null && "code" in e && "message" in e;
}

/** Normalize anything thrown by a command into a `FlussoApiError`. */
export function toApiError(e: unknown): FlussoApiError {
  if (e instanceof FlussoApiError) return e;
  if (isApiError(e)) return new FlussoApiError(e.code, String(e.message));
  if (typeof e === "string") {
    try {
      const parsed: unknown = JSON.parse(e);
      if (isApiError(parsed)) return new FlussoApiError(parsed.code, String(parsed.message));
    } catch {
      /* plain string */
    }
    return new FlussoApiError("internal", e);
  }
  if (e instanceof Error) return new FlussoApiError("internal", e.message);
  return new FlussoApiError("internal", String(e));
}

/** Human message of any error (for toasts and inline errors). */
export function errorMessage(e: unknown): string {
  return toApiError(e).message;
}

/** Commands whose arguments are all optional can be called without an argument object. */
type ArgsTuple<K extends CommandName> = Record<never, never> extends CommandArgs<K> ? [args?: CommandArgs<K>] : [args: CommandArgs<K>];

type MockModule = typeof import("./mock");
let mockPromise: Promise<MockModule> | null = null;
function loadMock(): Promise<MockModule> {
  mockPromise ??= import("./mock");
  return mockPromise;
}

/** Typed command call. Rejects with `FlussoApiError`. */
export async function invoke<K extends CommandName>(name: K, ...rest: ArgsTuple<K>): Promise<CommandResult<K>> {
  const args = (rest[0] ?? {}) as CommandArgs<K>;
  try {
    if (isTauri) {
      const { invoke: tauriInvoke } = await import("@tauri-apps/api/core");
      return await tauriInvoke<CommandResult<K>>(name, args as Record<string, unknown>);
    }
    const mock = await loadMock();
    return await mock.mockInvoke(name, args);
  } catch (e) {
    throw toApiError(e);
  }
}

export type Unlisten = () => void;

/** Typed event subscription. Returns a synchronous unsubscribe function. */
export function listen<E extends EventName>(name: E, handler: (payload: EventPayload<E>) => void): Unlisten {
  let disposed = false;
  let unlisten: Unlisten | null = null;
  const subscribe = async () => {
    if (isTauri) {
      const { listen: tauriListen } = await import("@tauri-apps/api/event");
      return tauriListen<AppEvents[E]>(name, (event) => handler(event.payload));
    }
    const mock = await loadMock();
    return mock.mockListen(name, handler);
  };
  subscribe()
    .then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    })
    .catch((e: unknown) => console.error(`listen(${name}) failed`, e));
  return () => {
    disposed = true;
    unlisten?.();
  };
}
