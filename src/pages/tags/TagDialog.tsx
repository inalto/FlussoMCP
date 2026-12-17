import { useEffect, useMemo, useState } from "react";
import { RadioGroup } from "radix-ui";
import { Check, Lock, Tag as TagIcon } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT, useLocalT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useApiMutation } from "@/lib/api/hooks";
import type { Tag, TagWithUsage } from "@/lib/api/types";
import { Button, Dialog, FormField, Input, TagChip, Textarea, toast } from "@/components/ui";
import { TAG_PALETTE, tagsMessages } from "./messages";

const MAX_NAME = 40;

/** Replaces spaces and commas with "-" (tag names travel in `?tags=a,b`). */
const sanitize = (v: string) => v.replace(/[\s,]+/g, "-");

export interface TagDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Tag being edited; null = create. */
  tag: TagWithUsage | null;
  /** Existing tags, to reject duplicate names. */
  existing: Tag[];
  /** Suggested color for a new tag. */
  suggestedColor: string;
  onSaved?: (tag: Tag, isNew: boolean) => void;
}

/** Create / edit a tag: name, color from a curated palette, description. */
export function TagDialog({ open, onOpenChange, tag, existing, suggestedColor, onSaved }: TagDialogProps) {
  const { t, language } = useT();
  const lt = useLocalT(tagsMessages);
  const create = useApiMutation("tag_create");
  const update = useApiMutation("tag_update");

  const [name, setName] = useState("");
  const [color, setColor] = useState(suggestedColor);
  const [description, setDescription] = useState("");
  const [touched, setTouched] = useState(false);
  const [submitted, setSubmitted] = useState(false);

  useEffect(() => {
    if (!open) return;
    setName(tag?.name ?? "");
    setColor(tag?.color ?? suggestedColor);
    setDescription(tag?.description ?? "");
    setTouched(false);
    setSubmitted(false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const trimmed = name.trim();
  const error = useMemo(() => {
    if (!trimmed) return lt("v.name");
    if (trimmed.length > MAX_NAME) return lt("v.nameLong");
    if (existing.some((x) => x.id !== tag?.id && x.name.toLowerCase() === trimmed.toLowerCase())) return lt("v.nameDup");
    return undefined;
  }, [existing, lt, tag?.id, trimmed]);

  const palette = TAG_PALETTE.some((p) => p.color.toLowerCase() === color.toLowerCase()) ? TAG_PALETTE : [...TAG_PALETTE, { name: { it: "Attuale", en: "Current" }, color }];
  const saving = create.isPending || update.isPending;

  const submit = () => {
    setSubmitted(true);
    if (error) return;
    const input = { name: trimmed, color, description: description.trim() || null };
    const fail = (e: unknown) => toast.error(lt("save.failed"), { description: errorMessage(e) });
    if (tag) {
      update.mutate(
        { id: tag.id, input },
        {
          onSuccess: (saved) => {
            toast.success(lt("save.updated", { name: saved.name }));
            onSaved?.(saved, false);
            onOpenChange(false);
          },
          onError: fail,
        },
      );
    } else {
      create.mutate(
        { input },
        {
          onSuccess: (saved) => {
            toast.success(lt("save.created", { name: saved.name }));
            onSaved?.(saved, true);
            onOpenChange(false);
          },
          onError: fail,
        },
      );
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => !saving && onOpenChange(o)}
      icon={<TagIcon />}
      title={tag ? lt("dlg.editTitle", { name: tag.name }) : lt("dlg.createTitle")}
      description={tag ? undefined : lt("dlg.createBody")}
      size="md"
      footerStart={
        <span className="flex items-center gap-2">
          <span className="text-fg-subtle">{lt("f.preview")}</span>
          <TagChip name={trimmed || "tag"} color={color} />
        </span>
      }
      footer={
        <>
          <Button variant="secondary" onClick={() => onOpenChange(false)} disabled={saving}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="tag-form" loading={saving} icon={<Check />}>
            {tag ? lt("save.update") : lt("save.create")}
          </Button>
        </>
      }
    >
      <form
        id="tag-form"
        noValidate
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <FormField
          label={lt("f.name")}
          htmlFor="tag-name"
          required
          error={(touched || submitted) && !tag?.builtin ? error : undefined}
          hint={tag?.builtin ? (
            <span className="inline-flex items-center gap-1">
              <Lock className="size-3" />
              {lt("f.name.locked")}
            </span>
          ) : (
            lt("f.name.hint")
          )}
        >
          <Input
            id="tag-name"
            value={name}
            maxLength={MAX_NAME + 10}
            disabled={tag?.builtin}
            invalid={(touched || submitted) && !!error && !tag?.builtin}
            placeholder={lt("f.name.placeholder")}
            autoComplete="off"
            spellCheck={false}
            onChange={(e) => setName(sanitize(e.target.value))}
            onBlur={() => setTouched(true)}
          />
        </FormField>

        <FormField label={lt("f.color")}>
          <RadioGroup.Root value={color} onValueChange={setColor} aria-label={lt("f.color")} className="flex flex-wrap gap-2" orientation="horizontal">
            {palette.map((p) => (
              <RadioGroup.Item
                key={p.color}
                value={p.color}
                aria-label={lt("color.label", { name: p.name[language] })}
                title={p.name[language]}
                className={cn(
                  "flex size-7 items-center justify-center rounded-full text-white shadow-xs transition-transform",
                  "hover:scale-110 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary focus-visible:ring-offset-2 focus-visible:ring-offset-surface",
                  "data-[state=checked]:ring-2 data-[state=checked]:ring-fg data-[state=checked]:ring-offset-2 data-[state=checked]:ring-offset-surface",
                )}
                style={{ backgroundColor: p.color }}
              >
                <RadioGroup.Indicator>
                  <Check className="size-3.5" strokeWidth={3} />
                </RadioGroup.Indicator>
              </RadioGroup.Item>
            ))}
          </RadioGroup.Root>
        </FormField>

        <FormField label={lt("f.desc")} htmlFor="tag-desc" hint={lt("f.desc.hint")}>
          <Textarea id="tag-desc" rows={2} value={description} placeholder={lt("f.desc.placeholder")} onChange={(e) => setDescription(e.target.value)} />
        </FormField>
      </form>
    </Dialog>
  );
}
