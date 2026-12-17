import { cn } from "@/lib/cn";
import wordmarkLight from "@/assets/brand/wordmark.svg";
import wordmarkDark from "@/assets/brand/wordmark-dark-bg.svg";

/**
 * FlussoMCP mark (wave closing into a check; the two dots are queued actions), from
 * assets/svg/mark.svg. Colors follow the theme: teal on light, light teal on dark.
 * `simple` drops the dots (assets/svg/mark-simple.svg), for sizes up to 32 px.
 */
export function BrandMark({ className, simple }: { className?: string; simple?: boolean }) {
  if (simple) {
    return (
      <svg viewBox="0 0 200 200" className={cn("text-primary", className)} aria-hidden>
        <g transform="translate(-2 2)">
          <path d="M22 104 C 44 66, 72 66, 92 104 L 120 140 L 182 58" fill="none" stroke="currentColor" strokeWidth="28" strokeLinecap="round" strokeLinejoin="round" />
        </g>
      </svg>
    );
  }
  return (
    <svg viewBox="0 0 200 200" className={cn("text-[#0B6E79] dark:text-[#4FC3CC]", className)} aria-hidden>
      <g transform="translate(-2.5 1)">
        <circle cx="22" cy="104" r="9" fill="currentColor" fillOpacity="0.35" />
        <circle cx="50" cy="104" r="10" fill="currentColor" fillOpacity="0.65" />
        <path d="M78 104 C 90 80, 106 80, 116 104 L 136 132 L 182 66" fill="none" stroke="currentColor" strokeWidth="20" strokeLinecap="round" strokeLinejoin="round" />
      </g>
    </svg>
  );
}

/** Horizontal logotype ("Flusso" + "MCP"), light and dark variants from assets/svg. */
export function Wordmark({ className }: { className?: string }) {
  return (
    <span className={cn("relative inline-flex", className)}>
      <img src={wordmarkLight} alt="FlussoMCP" className="h-full w-auto dark:hidden" draggable={false} />
      <img src={wordmarkDark} alt="FlussoMCP" className="hidden h-full w-auto dark:block" draggable={false} />
    </span>
  );
}
