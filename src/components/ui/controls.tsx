import { useId, type ReactNode } from "react";
import { Checkbox as C, Switch as S, ToggleGroup } from "radix-ui";
import { Check, Minus } from "lucide-react";
import { cn } from "@/lib/cn";

// ---------------------------------------------------------------------------------------------
// Switch
// ---------------------------------------------------------------------------------------------

export interface SwitchProps {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  disabled?: boolean;
  /** Visible label on the right (clickable). */
  label?: ReactNode;
  description?: ReactNode;
  size?: "sm" | "md";
  "aria-label"?: string;
  id?: string;
  className?: string;
}

export function Switch({ checked, onCheckedChange, disabled, label, description, size = "md", id, className, ...aria }: SwitchProps) {
  const autoId = useId();
  const switchId = id ?? autoId;
  const control = (
    <S.Root
      id={switchId}
      checked={checked}
      onCheckedChange={onCheckedChange}
      disabled={disabled}
      aria-label={aria["aria-label"]}
      className={cn(
        "relative inline-flex shrink-0 items-center rounded-full border border-transparent transition-colors duration-(--duration-base)",
        "bg-border-strong data-[state=checked]:bg-primary disabled:opacity-50",
        size === "sm" ? "h-4 w-7" : "h-5 w-9",
      )}
    >
      <S.Thumb
        className={cn(
          "block rounded-full bg-white shadow-sm transition-transform duration-(--duration-base) ease-(--ease-out-soft)",
          size === "sm" ? "size-3 translate-x-0.5 data-[state=checked]:translate-x-3.5" : "size-4 translate-x-0.5 data-[state=checked]:translate-x-[18px]",
        )}
      />
    </S.Root>
  );
  if (!label) return <span className={className}>{control}</span>;
  return (
    <div className={cn("flex items-start gap-2.5", className)}>
      <span className="pt-0.5">{control}</span>
      <label htmlFor={switchId} className={cn("flex flex-col gap-0.5", disabled && "opacity-60")}>
        <span className="text-base text-fg">{label}</span>
        {description ? <span className="text-sm text-fg-subtle">{description}</span> : null}
      </label>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// Checkbox
// ---------------------------------------------------------------------------------------------

export interface CheckboxProps {
  checked: boolean | "indeterminate";
  onCheckedChange: (checked: boolean) => void;
  disabled?: boolean;
  label?: ReactNode;
  description?: ReactNode;
  "aria-label"?: string;
  id?: string;
  className?: string;
  /** Stop click propagation (checkbox inside a clickable row). */
  stopPropagation?: boolean;
}

export function Checkbox({ checked, onCheckedChange, disabled, label, description, id, className, stopPropagation, ...aria }: CheckboxProps) {
  const autoId = useId();
  const boxId = id ?? autoId;
  const box = (
    <C.Root
      id={boxId}
      checked={checked}
      onCheckedChange={(v) => onCheckedChange(v === true)}
      disabled={disabled}
      aria-label={aria["aria-label"]}
      onClick={stopPropagation ? (e) => e.stopPropagation() : undefined}
      className={cn(
        "flex size-4 shrink-0 items-center justify-center rounded-xs border border-border-strong bg-surface shadow-xs transition-colors",
        "hover:border-fg-faint data-[state=checked]:border-primary data-[state=checked]:bg-primary data-[state=indeterminate]:border-primary data-[state=indeterminate]:bg-primary",
        "text-primary-fg disabled:opacity-50",
      )}
    >
      <C.Indicator>{checked === "indeterminate" ? <Minus className="size-3" strokeWidth={3} /> : <Check className="size-3" strokeWidth={3} />}</C.Indicator>
    </C.Root>
  );
  if (!label) return <span className={cn("inline-flex", className)}>{box}</span>;
  return (
    <div className={cn("flex items-start gap-2.5", className)}>
      <span className="pt-0.5">{box}</span>
      <label htmlFor={boxId} className={cn("flex flex-col gap-0.5", disabled && "opacity-60")}>
        <span className="text-base text-fg">{label}</span>
        {description ? <span className="text-sm text-fg-subtle">{description}</span> : null}
      </label>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// SegmentedControl
// ---------------------------------------------------------------------------------------------

export interface SegmentedOption<V extends string> {
  value: V;
  label: ReactNode;
  icon?: ReactNode;
  /** Small count/badge after the label. */
  count?: number;
  disabled?: boolean;
}

export interface SegmentedControlProps<V extends string> {
  value: V;
  onValueChange: (value: V) => void;
  options: SegmentedOption<V>[];
  size?: "sm" | "md";
  "aria-label": string;
  className?: string;
}

/** Mutually exclusive buttons (view switches, small enums). */
export function SegmentedControl<V extends string>({ value, onValueChange, options, size = "md", className, ...aria }: SegmentedControlProps<V>) {
  return (
    <ToggleGroup.Root
      type="single"
      value={value}
      onValueChange={(v) => v && onValueChange(v as V)}
      aria-label={aria["aria-label"]}
      className={cn("inline-flex items-center gap-0.5 rounded-md border border-border bg-surface-2 p-0.5", className)}
    >
      {options.map((o) => (
        <ToggleGroup.Item
          key={o.value}
          value={o.value}
          disabled={o.disabled}
          className={cn(
            "inline-flex items-center gap-1.5 rounded-sm font-medium text-fg-muted transition-colors duration-(--duration-fast)",
            "hover:text-fg data-[state=on]:bg-surface data-[state=on]:text-fg data-[state=on]:shadow-sm disabled:opacity-50",
            "[&_svg]:size-3.5",
            size === "sm" ? "h-6 px-2 text-xs" : "h-7 px-2.5 text-sm",
          )}
        >
          {o.icon}
          {o.label}
          {o.count !== undefined ? <span className="tabular text-fg-subtle">{o.count}</span> : null}
        </ToggleGroup.Item>
      ))}
    </ToggleGroup.Root>
  );
}
