import type { ReactNode } from "react";
import { Select as S } from "radix-ui";
import { Check, ChevronDown } from "lucide-react";
import { cn } from "@/lib/cn";

export interface SelectOption<V extends string = string> {
  value: V;
  label: ReactNode;
  /** Shown under the label in the menu. */
  description?: ReactNode;
  icon?: ReactNode;
  disabled?: boolean;
}

export interface SelectProps<V extends string = string> {
  value: V | undefined;
  onValueChange: (value: V) => void;
  options: SelectOption<V>[];
  placeholder?: string;
  size?: "sm" | "md";
  disabled?: boolean;
  invalid?: boolean;
  className?: string;
  /** Accessible label when there is no visible <label>. */
  "aria-label"?: string;
  id?: string;
}

/** Single-choice dropdown (Radix Select). Use "__all" style sentinel values for "any". */
export function Select<V extends string = string>({
  value,
  onValueChange,
  options,
  placeholder,
  size = "md",
  disabled,
  invalid,
  className,
  id,
  ...aria
}: SelectProps<V>) {
  return (
    <S.Root value={value} onValueChange={(v) => onValueChange(v as V)} disabled={disabled}>
      <S.Trigger
        id={id}
        aria-label={aria["aria-label"]}
        aria-invalid={invalid || undefined}
        className={cn(
          "inline-flex min-w-0 items-center justify-between gap-2 rounded-md border border-border-strong bg-surface text-left text-fg shadow-xs",
          "hover:border-fg-faint focus-visible:border-primary focus-visible:ring-3 focus-visible:ring-primary/20 focus-visible:outline-none",
          "data-[placeholder]:text-fg-subtle disabled:opacity-60 aria-[invalid=true]:border-danger",
          size === "sm" ? "h-7 px-2 text-sm" : "h-8 px-2.5 text-base",
          className,
        )}
      >
        <span className="truncate [&_svg]:mr-1.5 [&_svg]:inline [&_svg]:size-3.5 [&_svg]:align-[-2px]">
          <S.Value placeholder={placeholder} />
        </span>
        <S.Icon className="shrink-0 text-fg-subtle">
          <ChevronDown className="size-3.5" />
        </S.Icon>
      </S.Trigger>
      <S.Portal>
        <S.Content
          position="popper"
          sideOffset={4}
          collisionPadding={8}
          className={cn(
            "z-50 max-h-(--radix-select-content-available-height) min-w-(--radix-select-trigger-width) overflow-hidden rounded-lg border border-border bg-surface p-1 shadow-lg",
            "data-[state=open]:animate-pop-in",
          )}
        >
          <S.Viewport>
            {options.map((o) => (
              <S.Item
                key={o.value}
                value={o.value}
                disabled={o.disabled}
                className={cn(
                  "relative flex cursor-default items-start gap-2 rounded-md py-1.5 pr-7 pl-2 text-base text-fg outline-none select-none",
                  "data-[highlighted]:bg-surface-hover data-[disabled]:opacity-50",
                )}
              >
                {o.icon ? <span className="mt-0.5 text-fg-subtle [&_svg]:size-3.5">{o.icon}</span> : null}
                <span className="flex min-w-0 flex-col">
                  <S.ItemText>{o.label}</S.ItemText>
                  {o.description ? <span className="text-xs text-fg-subtle">{o.description}</span> : null}
                </span>
                <S.ItemIndicator className="absolute top-2 right-2 text-primary">
                  <Check className="size-3.5" />
                </S.ItemIndicator>
              </S.Item>
            ))}
          </S.Viewport>
        </S.Content>
      </S.Portal>
    </S.Root>
  );
}
