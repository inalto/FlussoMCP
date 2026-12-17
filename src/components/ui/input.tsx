import { forwardRef, type InputHTMLAttributes, type ReactNode, type TextareaHTMLAttributes } from "react";
import { Search, X } from "lucide-react";
import { cn } from "@/lib/cn";

const fieldBase =
  "w-full rounded-md border bg-surface text-fg placeholder:text-fg-subtle shadow-xs transition-[border-color,box-shadow] duration-(--duration-fast) " +
  "border-border-strong hover:border-fg-faint focus-visible:outline-none focus-visible:border-primary focus-visible:ring-3 focus-visible:ring-primary/20 " +
  "disabled:cursor-not-allowed disabled:bg-surface-2 disabled:text-fg-subtle " +
  "aria-[invalid=true]:border-danger aria-[invalid=true]:focus-visible:ring-danger/20";

export interface InputProps extends Omit<InputHTMLAttributes<HTMLInputElement>, "size"> {
  /** Icon or text inside the field, on the left. */
  leading?: ReactNode;
  /** Element inside the field, on the right (e.g. a unit or a button). */
  trailing?: ReactNode;
  size?: "sm" | "md";
  invalid?: boolean;
  /** Monospace (paths, hosts, keys). */
  mono?: boolean;
}

export const Input = forwardRef<HTMLInputElement, InputProps>(function Input(
  { className, leading, trailing, size = "md", invalid, mono, ...props },
  ref,
) {
  const input = (
    <input
      ref={ref}
      aria-invalid={invalid || props["aria-invalid"] || undefined}
      className={cn(
        fieldBase,
        size === "sm" ? "h-7 px-2 text-sm" : "h-8 px-2.5 text-base",
        mono && "font-mono text-sm",
        leading ? (size === "sm" ? "pl-7" : "pl-8") : null,
        trailing ? "pr-8" : null,
        !leading && !trailing && className,
      )}
      {...props}
    />
  );
  if (!leading && !trailing) return input;
  return (
    <div className={cn("relative flex items-center", className)}>
      {leading ? (
        <span className={cn("pointer-events-none absolute left-2.5 flex items-center text-fg-subtle [&_svg]:size-3.5", size === "sm" && "left-2")}>{leading}</span>
      ) : null}
      {input}
      {trailing ? <span className="absolute right-1.5 flex items-center text-fg-subtle">{trailing}</span> : null}
    </div>
  );
});

export interface TextareaProps extends TextareaHTMLAttributes<HTMLTextAreaElement> {
  invalid?: boolean;
  mono?: boolean;
}

export const Textarea = forwardRef<HTMLTextAreaElement, TextareaProps>(function Textarea({ className, invalid, mono, ...props }, ref) {
  return (
    <textarea
      ref={ref}
      aria-invalid={invalid || props["aria-invalid"] || undefined}
      className={cn(fieldBase, "min-h-20 resize-y px-2.5 py-2 text-base leading-relaxed", mono && "font-mono text-sm leading-normal", className)}
      {...props}
    />
  );
});

export interface SearchInputProps extends Omit<InputProps, "leading" | "trailing" | "onChange" | "value"> {
  value: string;
  onValueChange: (value: string) => void;
  clearLabel?: string;
}

/** Search field with a magnifier and a clear button; Escape clears. */
export const SearchInput = forwardRef<HTMLInputElement, SearchInputProps>(function SearchInput(
  { value, onValueChange, clearLabel = "Cancella", onKeyDown, ...props },
  ref,
) {
  return (
    <Input
      ref={ref}
      type="search"
      value={value}
      onChange={(e) => onValueChange(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Escape" && value) {
          e.preventDefault();
          e.stopPropagation();
          onValueChange("");
        } else if (e.key === "Escape") {
          (e.target as HTMLInputElement).blur();
        }
        onKeyDown?.(e);
      }}
      leading={<Search />}
      trailing={
        value ? (
          <button
            type="button"
            aria-label={clearLabel}
            onClick={() => onValueChange("")}
            className="flex size-5 items-center justify-center rounded-sm text-fg-subtle hover:bg-surface-hover hover:text-fg [&_svg]:size-3.5"
          >
            <X />
          </button>
        ) : null
      }
      {...props}
      className={cn("[&_input::-webkit-search-cancel-button]:hidden", props.className)}
    />
  );
});
