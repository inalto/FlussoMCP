import { useEffect, useState } from "react";
import { RadioGroup } from "radix-ui";
import { Check, FolderPlus } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT, useLocalT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useApiMutation } from "@/lib/api/hooks";
import type { Category } from "@/lib/api/types";
import { Button, Dialog, FormField, Input, TAG_COLORS, toast } from "@/components/ui";
import { CATEGORY_ICONS } from "./helpers";
import { foldersMessages } from "./messages";

export interface CategoryDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Category being edited; null = create. */
  category: Category | null;
  existing: Category[];
  onSaved?: (category: Category, isNew: boolean) => void;
}

/** Create / rename a folder category, with icon and color. */
export function CategoryDialog({ open, onOpenChange, category, existing, onSaved }: CategoryDialogProps) {
  const { t } = useT();
  const lt = useLocalT(foldersMessages);
  const create = useApiMutation("category_create");
  const update = useApiMutation("category_update");

  const [name, setName] = useState("");
  const [icon, setIcon] = useState("folder");
  const [color, setColor] = useState(TAG_COLORS[0]);
  const [submitted, setSubmitted] = useState(false);
  const [touched, setTouched] = useState(false);

  useEffect(() => {
    if (!open) return;
    setName(category?.name ?? "");
    setIcon(category?.icon ?? "folder");
    setColor(category?.color ?? TAG_COLORS[existing.length % TAG_COLORS.length]);
    setSubmitted(false);
    setTouched(false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const trimmed = name.trim();
  const error = !trimmed
    ? lt("cat.vName")
    : existing.some((c) => c.id !== category?.id && c.name.toLowerCase() === trimmed.toLowerCase())
      ? lt("cat.vDup")
      : undefined;
  const showError = (submitted || touched) && error;
  const saving = create.isPending || update.isPending;
  const SelectedIcon = CATEGORY_ICONS[icon] ?? CATEGORY_ICONS.folder;

  const submit = () => {
    setSubmitted(true);
    if (error) return;
    const input = { name: trimmed, icon, color };
    const fail = (e: unknown) => toast.error(lt("cat.failed"), { description: errorMessage(e) });
    if (category) {
      update.mutate(
        { id: category.id, input },
        {
          onSuccess: (saved) => {
            toast.success(lt("cat.updated", { name: saved.name }));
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
            toast.success(lt("cat.created", { name: saved.name }));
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
      icon={<FolderPlus />}
      title={category ? lt("cat.editTitle") : lt("cat.createTitle")}
      size="md"
      footerStart={
        <span className="flex items-center gap-2">
          <span className="flex size-6 items-center justify-center rounded-md" style={{ color, backgroundColor: `color-mix(in srgb, ${color} 14%, transparent)` }}>
            <SelectedIcon className="size-3.5" />
          </span>
          <span className="truncate font-medium text-fg">{trimmed || "—"}</span>
        </span>
      }
      footer={
        <>
          <Button variant="secondary" onClick={() => onOpenChange(false)} disabled={saving}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="category-form" loading={saving} icon={<Check />}>
            {category ? lt("cat.save") : lt("cat.create")}
          </Button>
        </>
      }
    >
      <form
        id="category-form"
        noValidate
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <FormField label={lt("cat.name")} htmlFor="cat-name" required error={showError || undefined}>
          <Input
            id="cat-name"
            value={name}
            invalid={!!showError}
            placeholder={lt("cat.name.placeholder")}
            autoComplete="off"
            onChange={(e) => setName(e.target.value)}
            onBlur={() => setTouched(true)}
          />
        </FormField>

        <FormField label={lt("cat.icon")}>
          <RadioGroup.Root value={icon} onValueChange={setIcon} aria-label={lt("cat.icon")} className="grid grid-cols-8 gap-1.5">
            {Object.entries(CATEGORY_ICONS).map(([key, Icon]) => (
              <RadioGroup.Item
                key={key}
                value={key}
                aria-label={lt("cat.iconLabel", { name: key })}
                title={key}
                className={cn(
                  "flex size-9 items-center justify-center rounded-md border border-border text-fg-muted transition-colors hover:bg-surface-hover hover:text-fg",
                  "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary",
                  "data-[state=checked]:border-primary data-[state=checked]:bg-primary-soft data-[state=checked]:text-primary-soft-fg",
                )}
              >
                <Icon className="size-4" />
              </RadioGroup.Item>
            ))}
          </RadioGroup.Root>
        </FormField>

        <FormField label={lt("cat.color")}>
          <RadioGroup.Root value={color} onValueChange={setColor} aria-label={lt("cat.color")} className="flex flex-wrap gap-2">
            {(TAG_COLORS.includes(color) ? TAG_COLORS : [...TAG_COLORS, color]).map((c) => (
              <RadioGroup.Item
                key={c}
                value={c}
                aria-label={lt("cat.colorLabel", { name: c })}
                className={cn(
                  "flex size-7 items-center justify-center rounded-full text-white shadow-xs transition-transform hover:scale-110",
                  "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary focus-visible:ring-offset-2 focus-visible:ring-offset-surface",
                  "data-[state=checked]:ring-2 data-[state=checked]:ring-fg data-[state=checked]:ring-offset-2 data-[state=checked]:ring-offset-surface",
                )}
                style={{ backgroundColor: c }}
              >
                <RadioGroup.Indicator>
                  <Check className="size-3.5" strokeWidth={3} />
                </RadioGroup.Indicator>
              </RadioGroup.Item>
            ))}
          </RadioGroup.Root>
        </FormField>
      </form>
    </Dialog>
  );
}
