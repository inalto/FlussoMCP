import { Fragment, useMemo, useState, type ReactNode } from "react";
import { createTwoFilesPatch, diffWordsWithSpace } from "diff";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";

// ---------------------------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------------------------

export type DiffLineKind = "context" | "add" | "del";

export interface DiffLine {
  kind: DiffLineKind;
  text: string;
  oldNo: number | null;
  newNo: number | null;
}

export interface DiffHunk {
  header: string;
  lines: DiffLine[];
}

export interface ParsedDiff {
  hunks: DiffHunk[];
  additions: number;
  deletions: number;
}

const HUNK_RE = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(.*)$/;

/** Parse a unified diff (as produced by `diff`/git). File headers are ignored. */
export function parseUnifiedDiff(diff: string): ParsedDiff {
  const hunks: DiffHunk[] = [];
  let current: DiffHunk | null = null;
  let oldNo = 0;
  let newNo = 0;
  let additions = 0;
  let deletions = 0;
  for (const raw of diff.split("\n")) {
    const m = HUNK_RE.exec(raw);
    if (m) {
      oldNo = Number(m[1]);
      newNo = Number(m[3]);
      current = { header: raw, lines: [] };
      hunks.push(current);
      continue;
    }
    if (!current) continue; // file headers (---, +++, Index:, ===)
    if (raw.startsWith("\\")) continue; // "\ No newline at end of file"
    const marker = raw[0];
    const text = raw.slice(1);
    if (marker === "+") {
      current.lines.push({ kind: "add", text, oldNo: null, newNo: newNo++ });
      additions += 1;
    } else if (marker === "-") {
      current.lines.push({ kind: "del", text, oldNo: oldNo++, newNo: null });
      deletions += 1;
    } else if (marker === " " || raw === "") {
      current.lines.push({ kind: "context", text, oldNo: oldNo++, newNo: newNo++ });
    }
  }
  // Drop a trailing empty context line produced by the final newline of the patch.
  const last = hunks[hunks.length - 1];
  if (last) {
    const tail = last.lines[last.lines.length - 1];
    if (tail && tail.kind === "context" && tail.text === "") last.lines.pop();
  }
  return { hunks, additions, deletions };
}

/** Unified diff between two texts. */
export function makeUnifiedDiff(oldText: string, newText: string, name = "file", context = 3): string {
  return createTwoFilesPatch(`a/${name}`, `b/${name}`, oldText, newText, undefined, undefined, { context });
}

// ---------------------------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------------------------

interface Row {
  left: DiffLine | null;
  right: DiffLine | null;
}

/** Pairs deletions with following additions so split view lines up. */
function toSplitRows(lines: DiffLine[]): Row[] {
  const rows: Row[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (line.kind === "context") {
      rows.push({ left: line, right: line });
      i += 1;
      continue;
    }
    const dels: DiffLine[] = [];
    const adds: DiffLine[] = [];
    while (i < lines.length && lines[i].kind === "del") dels.push(lines[i++]);
    while (i < lines.length && lines[i].kind === "add") adds.push(lines[i++]);
    const n = Math.max(dels.length, adds.length);
    for (let k = 0; k < n; k++) rows.push({ left: dels[k] ?? null, right: adds[k] ?? null });
  }
  return rows;
}

/** Word-level highlight of what changed between a removed and an added line. */
function inlineSegments(oldText: string, newText: string, side: "del" | "add"): ReactNode {
  if (oldText.length + newText.length > 2000) return side === "del" ? oldText : newText;
  const parts = diffWordsWithSpace(oldText, newText);
  const changed = parts.filter((p) => p.added || p.removed).reduce((n, p) => n + p.value.length, 0);
  // Mostly different lines: word highlighting would be noise.
  if (changed > Math.max(oldText.length, newText.length) * 0.7) return side === "del" ? oldText : newText;
  return parts.map((p, i) => {
    if (side === "del" && p.added) return null;
    if (side === "add" && p.removed) return null;
    const mark = (side === "del" && p.removed) || (side === "add" && p.added);
    return mark ? (
      <mark key={i} className={cn("rounded-[2px] text-inherit", side === "del" ? "bg-diff-del-gutter" : "bg-diff-add-gutter")}>
        {p.value}
      </mark>
    ) : (
      <Fragment key={i}>{p.value}</Fragment>
    );
  });
}

const gutter = "w-10 shrink-0 select-none px-1.5 text-right text-fg-faint tabular";

function lineBg(kind: DiffLineKind | "empty") {
  return kind === "add" ? "bg-diff-add-bg" : kind === "del" ? "bg-diff-del-bg" : kind === "empty" ? "bg-surface-2" : "";
}

function Marker({ kind }: { kind: DiffLineKind }) {
  return (
    <span className={cn("w-4 shrink-0 select-none text-center", kind === "add" ? "text-diff-add-fg" : kind === "del" ? "text-diff-del-fg" : "text-transparent")}>
      {kind === "add" ? "+" : kind === "del" ? "−" : " "}
    </span>
  );
}

export interface DiffViewProps {
  /** Unified diff text. */
  diff: string;
  mode?: "unified" | "split";
  /** Max rows rendered before "show all". */
  limit?: number;
  wrap?: boolean;
  className?: string;
}

/** Diff with line numbers, unified or side by side, with word-level highlights. */
export function DiffView({ diff, mode = "unified", limit = 1500, wrap = false, className }: DiffViewProps) {
  const { t } = useT();
  const parsed = useMemo(() => parseUnifiedDiff(diff), [diff]);
  const [showAll, setShowAll] = useState(false);

  // Pairs for inline highlights (unified): del index -> add text and vice versa.
  const pairs = useMemo(() => {
    const map = new Map<DiffLine, string>();
    for (const h of parsed.hunks) {
      for (const r of toSplitRows(h.lines)) {
        if (r.left && r.right && r.left.kind === "del" && r.right.kind === "add") {
          map.set(r.left, r.right.text);
          map.set(r.right, r.left.text);
        }
      }
    }
    return map;
  }, [parsed]);

  if (parsed.hunks.length === 0) {
    return <div className={cn("rounded-lg border border-border bg-surface-2 px-3 py-6 text-center text-sm text-fg-subtle", className)}>{t("diff.noChanges")}</div>;
  }

  let budget = showAll ? Infinity : limit;
  const textClass = cn("min-w-0 flex-1 pr-3", wrap ? "break-all whitespace-pre-wrap" : "whitespace-pre");

  const content = (text: string, line: DiffLine) => {
    const other = pairs.get(line);
    if (other === undefined || line.kind === "context") return text || " ";
    return inlineSegments(line.kind === "del" ? text : other, line.kind === "del" ? other : text, line.kind === "del" ? "del" : "add");
  };

  return (
    <div className={cn("selectable overflow-hidden rounded-lg border border-border bg-surface font-mono text-sm leading-[20px]", className)}>
      <div className="overflow-x-auto">
        <div className={cn(wrap ? "" : "w-max min-w-full")}>
          {parsed.hunks.map((hunk, hi) => {
            if (budget <= 0) return null;
            const header = (
              <div key={`h${hi}`} className="flex bg-diff-hunk-bg text-fg-subtle">
                <span className="px-3 py-0.5 text-xs">{hunk.header}</span>
              </div>
            );
            if (mode === "split") {
              const rows = toSplitRows(hunk.lines);
              const shown = rows.slice(0, budget);
              budget -= shown.length;
              return (
                <Fragment key={hi}>
                  {header}
                  {shown.map((r, ri) => (
                    <div key={ri} className="grid grid-cols-2">
                      {[r.left, r.right].map((line, side) => {
                        const kind = line ? (side === 0 && line.kind === "add" ? "empty" : line.kind) : "empty";
                        return (
                          <div key={side} className={cn("flex min-w-0", lineBg(kind), side === 0 && "border-r border-border")}>
                            <span className={gutter}>{line ? (side === 0 ? line.oldNo : line.newNo) : ""}</span>
                            {line ? <Marker kind={line.kind} /> : <span className="w-4 shrink-0" />}
                            <span className={cn(textClass, line?.kind === "add" && "text-diff-add-fg", line?.kind === "del" && "text-diff-del-fg")}>
                              {line ? content(line.text, line) : ""}
                            </span>
                          </div>
                        );
                      })}
                    </div>
                  ))}
                </Fragment>
              );
            }
            const shown = hunk.lines.slice(0, budget);
            budget -= shown.length;
            return (
              <Fragment key={hi}>
                {header}
                {shown.map((line, li) => (
                  <div key={li} className={cn("flex", lineBg(line.kind))}>
                    <span className={gutter}>{line.oldNo ?? ""}</span>
                    <span className={gutter}>{line.newNo ?? ""}</span>
                    <Marker kind={line.kind} />
                    <span className={cn(textClass, line.kind === "add" && "text-diff-add-fg", line.kind === "del" && "text-diff-del-fg")}>{content(line.text, line)}</span>
                  </div>
                ))}
              </Fragment>
            );
          })}
        </div>
      </div>
      {!showAll && budget <= 0 ? (
        <button type="button" onClick={() => setShowAll(true)} className="w-full border-t border-border bg-surface-2 py-2 font-sans text-sm font-medium text-primary hover:bg-surface-hover">
          {t("diff.showAll")}
        </button>
      ) : null}
    </div>
  );
}

/** "+12 −3" summary. */
export function DiffStat({ additions, deletions, className }: { additions: number; deletions: number; className?: string }) {
  return (
    <span className={cn("inline-flex items-center gap-1.5 font-mono text-xs tabular", className)}>
      <span className="text-success-fg">+{additions}</span>
      <span className="text-danger-fg">−{deletions}</span>
    </span>
  );
}
