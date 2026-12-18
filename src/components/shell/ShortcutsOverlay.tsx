import { Keyboard } from "lucide-react";
import { useT, type MessageKey } from "@/i18n";
import { setUi, useUi } from "@/lib/ui-store";
import { Dialog, KbdCombo } from "@/components/ui";

const GROUPS: { title: MessageKey; items: [string[], MessageKey][] }[] = [
  {
    title: "shortcuts.group.general",
    items: [
      [["mod+k"], "shortcuts.palette"],
      [["?"], "shortcuts.help"],
      [["mod+1", "mod+9"], "shortcuts.navigate"],
      [["mod+0"], "shortcuts.telegram"],
      [["mod+shift+p"], "shortcuts.pause"],
      [["escape"], "shortcuts.escape"],
    ],
  },
  {
    title: "shortcuts.group.queue",
    items: [
      [["j", "k"], "shortcuts.nextPrev"],
      [["a"], "shortcuts.approve"],
      [["r"], "shortcuts.reject"],
      [["e"], "shortcuts.edit"],
      [["x"], "shortcuts.select"],
      [["shift+a"], "shortcuts.approveSelected"],
      [["mod+a"], "shortcuts.selectAll"],
      [["/"], "shortcuts.search"],
      [["mod+enter"], "shortcuts.submit"],
    ],
  },
];

export function ShortcutsOverlay() {
  const { t } = useT();
  const open = useUi("shortcutsOpen");
  return (
    <Dialog open={open} onOpenChange={(v) => setUi({ shortcutsOpen: v })} title={t("shortcuts.title")} icon={<Keyboard />} size="md">
      <div className="grid gap-6 sm:grid-cols-2">
        {GROUPS.map((g) => (
          <section key={g.title}>
            <h3 className="mb-2 text-2xs font-semibold tracking-wider text-fg-subtle uppercase">{t(g.title)}</h3>
            <ul className="flex flex-col">
              {g.items.map(([combos, label]) => (
                <li key={label} className="flex items-center justify-between gap-3 border-b border-border/60 py-1.5 last:border-0">
                  <span className="text-base text-fg-muted">{t(label)}</span>
                  <span className="flex shrink-0 items-center gap-1 text-fg-subtle">
                    {combos.map((c, i) => (
                      <span key={c} className="flex items-center gap-1">
                        {i > 0 ? <span className="text-xs">{combos.length === 2 && c.startsWith("mod+") ? "…" : "/"}</span> : null}
                        <KbdCombo combo={c} />
                      </span>
                    ))}
                  </span>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
    </Dialog>
  );
}
