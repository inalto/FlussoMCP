import type { ReactNode } from "react";
import { DropdownMenu as DM, Popover as P, Tabs as T } from "radix-ui";
import { Check, ChevronRight } from "lucide-react";
import { cn } from "@/lib/cn";
import { KbdCombo } from "./kbd";

// ---------------------------------------------------------------------------------------------
// DropdownMenu
// ---------------------------------------------------------------------------------------------

const menuContent =
  "z-50 min-w-48 overflow-hidden rounded-lg border border-border bg-surface p-1 shadow-lg data-[state=open]:animate-pop-in";
const menuItem =
  "relative flex cursor-default items-center gap-2 rounded-md px-2 py-1.5 text-base text-fg outline-none select-none " +
  "data-[highlighted]:bg-surface-hover data-[disabled]:opacity-50 [&_svg]:size-3.5 [&_svg]:shrink-0 [&_svg]:text-fg-subtle";

export const DropdownMenu = DM.Root;
export const DropdownMenuTrigger = DM.Trigger;
export const DropdownMenuGroup = DM.Group;

export function DropdownMenuContent({
  children,
  align = "end",
  side = "bottom",
  className,
}: {
  children: ReactNode;
  align?: "start" | "center" | "end";
  side?: "top" | "bottom" | "left" | "right";
  className?: string;
}) {
  return (
    <DM.Portal>
      <DM.Content align={align} side={side} sideOffset={4} collisionPadding={8} className={cn(menuContent, className)}>
        {children}
      </DM.Content>
    </DM.Portal>
  );
}

export interface DropdownMenuItemProps {
  children: ReactNode;
  icon?: ReactNode;
  /** Shortcut hint, e.g. "shift+a". */
  shortcut?: string;
  onSelect?: (e: Event) => void;
  disabled?: boolean;
  destructive?: boolean;
  description?: ReactNode;
}

export function DropdownMenuItem({ children, icon, shortcut, onSelect, disabled, destructive, description }: DropdownMenuItemProps) {
  return (
    <DM.Item
      onSelect={onSelect}
      disabled={disabled}
      className={cn(menuItem, destructive && "text-danger-fg data-[highlighted]:bg-danger-soft [&_svg]:text-danger-fg", description && "items-start")}
    >
      {icon ? <span className={cn(description && "mt-0.5")}>{icon}</span> : null}
      <span className="flex min-w-0 flex-1 flex-col">
        <span>{children}</span>
        {description ? <span className="text-xs text-fg-subtle">{description}</span> : null}
      </span>
      {shortcut ? <KbdCombo combo={shortcut} className="ml-4" /> : null}
    </DM.Item>
  );
}

export function DropdownMenuCheckboxItem({
  children,
  checked,
  onCheckedChange,
}: {
  children: ReactNode;
  checked: boolean;
  onCheckedChange: (v: boolean) => void;
}) {
  return (
    <DM.CheckboxItem checked={checked} onCheckedChange={onCheckedChange} onSelect={(e) => e.preventDefault()} className={cn(menuItem, "pl-7")}>
      <DM.ItemIndicator className="absolute left-2">
        <Check className="text-primary!" />
      </DM.ItemIndicator>
      {children}
    </DM.CheckboxItem>
  );
}

export function DropdownMenuLabel({ children }: { children: ReactNode }) {
  return <DM.Label className="px-2 pt-1.5 pb-1 text-2xs font-semibold tracking-wide text-fg-subtle uppercase">{children}</DM.Label>;
}

export function DropdownMenuSeparator() {
  return <DM.Separator className="-mx-1 my-1 h-px bg-border" />;
}

export function DropdownMenuSub({ label, icon, children }: { label: ReactNode; icon?: ReactNode; children: ReactNode }) {
  return (
    <DM.Sub>
      <DM.SubTrigger className={cn(menuItem, "data-[state=open]:bg-surface-hover")}>
        {icon}
        <span className="flex-1">{label}</span>
        <ChevronRight />
      </DM.SubTrigger>
      <DM.Portal>
        <DM.SubContent sideOffset={6} className={menuContent}>
          {children}
        </DM.SubContent>
      </DM.Portal>
    </DM.Sub>
  );
}

// ---------------------------------------------------------------------------------------------
// Popover
// ---------------------------------------------------------------------------------------------

export const Popover = P.Root;
export const PopoverTrigger = P.Trigger;
export const PopoverAnchor = P.Anchor;

export function PopoverContent({
  children,
  align = "start",
  side = "bottom",
  className,
  onOpenAutoFocus,
}: {
  children: ReactNode;
  align?: "start" | "center" | "end";
  side?: "top" | "bottom" | "left" | "right";
  className?: string;
  onOpenAutoFocus?: (e: Event) => void;
}) {
  return (
    <P.Portal>
      <P.Content
        align={align}
        side={side}
        sideOffset={6}
        collisionPadding={8}
        onOpenAutoFocus={onOpenAutoFocus}
        className={cn("z-50 rounded-lg border border-border bg-surface p-3 shadow-lg data-[state=open]:animate-pop-in", className)}
      >
        {children}
      </P.Content>
    </P.Portal>
  );
}

// ---------------------------------------------------------------------------------------------
// Tabs (underline style)
// ---------------------------------------------------------------------------------------------

export interface TabItem<V extends string> {
  value: V;
  label: ReactNode;
  icon?: ReactNode;
  count?: number;
  /** Highlight the count (e.g. pending items). */
  countTone?: "neutral" | "pending";
}

export interface TabsProps<V extends string> {
  value: V;
  onValueChange: (v: V) => void;
  items: TabItem<V>[];
  className?: string;
  /** Tab panels; omit when the tabs only drive state. */
  children?: ReactNode;
  "aria-label"?: string;
}

export function Tabs<V extends string>({ value, onValueChange, items, className, children, ...aria }: TabsProps<V>) {
  return (
    <T.Root value={value} onValueChange={(v) => onValueChange(v as V)} className="flex min-h-0 flex-col">
      <T.List aria-label={aria["aria-label"]} className={cn("flex items-center gap-4 border-b border-border", className)}>
        {items.map((it) => (
          <T.Trigger
            key={it.value}
            value={it.value}
            className={cn(
              "relative -mb-px inline-flex h-9 items-center gap-1.5 border-b-2 border-transparent text-base font-medium text-fg-subtle transition-colors",
              "hover:text-fg data-[state=active]:border-primary data-[state=active]:text-fg [&_svg]:size-3.5",
            )}
          >
            {it.icon}
            {it.label}
            {it.count !== undefined ? (
              <span
                className={cn(
                  "inline-flex h-[18px] min-w-[18px] items-center justify-center rounded-full px-1.5 font-display text-2xs font-bold tabular",
                  it.countTone === "pending" && it.count > 0 ? "bg-pending text-[#3d2400]" : "bg-neutral-soft text-neutral-fg",
                )}
              >
                {it.count}
              </span>
            ) : null}
          </T.Trigger>
        ))}
      </T.List>
      {children}
    </T.Root>
  );
}

export const TabsContent = T.Content;
