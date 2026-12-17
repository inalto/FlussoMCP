import { createContext, useCallback, useContext, useMemo, type ReactNode } from "react";
import type { Language } from "@/lib/api/types";
import { it, type MessageKey } from "./it";
import { en } from "./en";

export type { MessageKey } from "./it";
export type TParams = Record<string, string | number | null | undefined>;

const dictionaries: Record<Language, Record<MessageKey, string>> = { it, en };

const STORAGE_KEY = "flusso.language";

/** Last language used, for the very first render before settings arrive. */
export function initialLanguage(): Language {
  try {
    const stored = localStorage.getItem(STORAGE_KEY);
    if (stored === "it" || stored === "en") return stored;
  } catch {
    /* storage unavailable */
  }
  return "it";
}

/** Replace `{name}` placeholders. Missing params are left visible to surface mistakes. */
export function interpolate(template: string, params?: TParams): string {
  if (!params) return template;
  return template.replace(/\{(\w+)\}/g, (match, name: string) => {
    const value = params[name];
    return value === undefined || value === null ? match : String(value);
  });
}

/** Keys that have `_one` / `_other` variants, without the suffix. */
type PluralBase<K extends string> = K extends `${infer B}_other` ? B : never;
export type PluralKey = PluralBase<MessageKey>;

export interface I18n {
  language: Language;
  /** Translate a key of the shared dictionary. */
  t: (key: MessageKey, params?: TParams) => string;
  /** Plural form: picks `<key>_one` or `<key>_other`; `{count}` is filled in. */
  tn: (key: PluralKey, count: number, params?: TParams) => string;
  /** BCP 47 locale for Intl APIs. */
  locale: string;
}

function makeI18n(language: Language): I18n {
  const dict = dictionaries[language];
  const locale = language === "it" ? "it-IT" : "en-GB";
  const t = (key: MessageKey, params?: TParams) => interpolate(dict[key] ?? it[key] ?? key, params);
  const tn = (key: PluralKey, count: number, params?: TParams) => {
    const k = `${key}_${count === 1 ? "one" : "other"}` as MessageKey;
    return t(k, { count, ...params });
  };
  return { language, t, tn, locale };
}

const I18nContext = createContext<I18n>(makeI18n("it"));

export function I18nProvider({ language, children }: { language: Language; children: ReactNode }) {
  const value = useMemo(() => {
    try {
      localStorage.setItem(STORAGE_KEY, language);
    } catch {
      /* storage unavailable */
    }
    document.documentElement.lang = language;
    return makeI18n(language);
  }, [language]);
  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

/** Shared dictionary: `const { t, tn, language } = useT();` */
export function useT(): I18n {
  return useContext(I18nContext);
}

/**
 * Page-local dictionary, for strings that only one page uses. Italian is the reference shape;
 * English must provide the same keys.
 *
 * ```ts
 * const messages = { it: { title: "Account" }, en: { title: "Accounts" } } satisfies LocalMessages;
 * const lt = useLocalT(messages); lt("title");
 * ```
 */
export type LocalMessages<K extends string = string> = { it: Record<K, string>; en: Record<K, string> };

export function useLocalT<K extends string>(messages: { it: Record<K, string>; en: Record<K, string> }) {
  const { language } = useT();
  return useCallback(
    (key: K, params?: TParams) => interpolate(messages[language][key] ?? messages.it[key] ?? key, params),
    [language, messages],
  );
}
