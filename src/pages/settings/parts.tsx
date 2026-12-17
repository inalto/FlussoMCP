import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Check } from "lucide-react";
import { cn } from "@/lib/cn";
import { errorMessage } from "@/lib/api";
import { Card, Input, Spinner, toast } from "@/components/ui";
import { useLocalT } from "@/i18n";
import { settingsMessages } from "./messages";

/** A titled block of the settings page; `id` is the anchor used by the side navigation. */
export function SettingsSection({ id, title, description, children }: { id: string; title: string; description: string; children: ReactNode }) {
  return (
    <section id={`sec-${id}`} data-section={id} aria-labelledby={`h-${id}`} className="scroll-mt-6">
      <h2 id={`h-${id}`} className="font-display text-lg font-bold text-fg">
        {title}
      </h2>
      <p className="mt-0.5 mb-3 text-sm text-fg-subtle">{description}</p>
      <Card className="divide-y divide-border">{children}</Card>
    </section>
  );
}

/** One setting: text on the left, control on the right (stacked when `stacked`). */
export function SettingRow({
  title,
  description,
  htmlFor,
  children,
  stacked,
  className,
}: {
  title?: ReactNode;
  description?: ReactNode;
  htmlFor?: string;
  children?: ReactNode;
  stacked?: boolean;
  className?: string;
}) {
  return (
    <div className={cn("flex gap-4 px-4 py-3.5", stacked ? "flex-col" : "flex-wrap items-center justify-between", className)}>
      {title || description ? (
        <div className={cn("min-w-0", !stacked && "max-w-[460px] flex-1 basis-[260px]")}>
          {title ? (
            <label htmlFor={htmlFor} className="text-base font-medium text-fg">
              {title}
            </label>
          ) : null}
          {description ? <p className="mt-0.5 text-sm text-fg-subtle">{description}</p> : null}
        </div>
      ) : null}
      {children ? <div className={cn("shrink-0", stacked && "w-full")}>{children}</div> : null}
    </div>
  );
}

/**
 * Whole-number setting with inline validation. The draft is checked while typing and saved on
 * Enter or when the field loses focus; a failed save puts the stored value back.
 */
export function NumberSetting({
  title,
  description,
  hint,
  value,
  min,
  max,
  unit,
  onCommit,
}: {
  title: string;
  description?: ReactNode;
  hint?: ReactNode;
  value: number | undefined;
  min: number;
  max: number;
  unit: string;
  onCommit: (value: number) => Promise<unknown>;
}) {
  const lt = useLocalT(settingsMessages);
  const id = useId();
  const [draft, setDraft] = useState(value === undefined ? "" : String(value));
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState(false);
  const focused = useRef(false);
  const timer = useRef<number | null>(null);

  useEffect(() => {
    if (!focused.current && value !== undefined) setDraft(String(value));
  }, [value]);
  useEffect(
    () => () => {
      if (timer.current) window.clearTimeout(timer.current);
    },
    [],
  );

  const trimmed = draft.trim();
  const parsed = /^-?\d+$/.test(trimmed) ? Number(trimmed) : null;
  const error =
    trimmed === ""
      ? lt("invalidNumber")
      : parsed === null
        ? lt("invalidNumber")
        : parsed < min || parsed > max
          ? lt("outOfRange", { min, max })
          : null;

  const commit = async () => {
    if (error || parsed === null || parsed === value || busy) return;
    setBusy(true);
    try {
      await onCommit(parsed);
      setSaved(true);
      if (timer.current) window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => setSaved(false), 1800);
    } catch (e) {
      setDraft(value === undefined ? "" : String(value));
      toast.error(lt("saveFailed"), { description: errorMessage(e) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <SettingRow title={title} description={description} htmlFor={id}>
      <div className="flex flex-col items-end gap-1">
        <div className="flex items-center gap-2">
          <span className="flex h-4 w-14 items-center justify-end gap-1 text-xs text-success-fg" aria-live="polite">
            {busy ? <Spinner className="size-3" /> : saved ? <><Check className="size-3" />{lt("saved")}</> : null}
          </span>
          <Input
            id={id}
            inputMode="numeric"
            value={draft}
            invalid={!!error}
            aria-describedby={`${id}-msg`}
            className={cn(unit ? "w-[168px] [&_input]:pr-[4.5rem]" : "w-[120px]", "[&_input]:text-right [&_input]:tabular")}
            trailing={unit ? <span className="pr-1 text-xs text-fg-subtle">{unit}</span> : undefined}
            onFocus={() => (focused.current = true)}
            onBlur={() => {
              focused.current = false;
              if (error) setDraft(value === undefined ? "" : String(value));
              else void commit();
            }}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                void commit();
              }
              if (e.key === "Escape") {
                setDraft(value === undefined ? "" : String(value));
              }
            }}
          />
        </div>
        <p id={`${id}-msg`} className={cn("max-w-[300px] text-right text-xs", error ? "text-danger-fg" : "text-fg-subtle")}>
          {error ?? hint}
        </p>
      </div>
    </SettingRow>
  );
}
