import { useEffect, useMemo, useState } from "react";
import { Save, Trash2, Undo2 } from "lucide-react";
import { useT, useLocalT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useApiMutation } from "@/lib/api/hooks";
import type { Guideline, GuidelineInput, GuidelineScope } from "@/lib/api/types";
import { useHotkey } from "@/lib/hooks";
import { Button, ConfirmDialog, FormField, Input, SegmentedControl, Switch, TagPicker, Textarea, modKey, toast } from "@/components/ui";
import { messages } from "./messages";

const TITLE_MAX = 80;

export interface EditorDraft {
  title: string;
  body: string;
  scope: GuidelineScope;
  enabled: boolean;
  tag_ids: string[];
}

export function draftOf(g: Guideline | null, seed?: Partial<EditorDraft>): EditorDraft {
  return {
    title: g?.title ?? seed?.title ?? "",
    body: g?.body ?? seed?.body ?? "",
    scope: g?.scope ?? seed?.scope ?? "global",
    enabled: g?.enabled ?? seed?.enabled ?? true,
    tag_ids: g?.tag_ids ?? seed?.tag_ids ?? [],
  };
}

const sameDraft = (a: EditorDraft, b: EditorDraft) =>
  a.title === b.title &&
  a.body === b.body &&
  a.scope === b.scope &&
  a.enabled === b.enabled &&
  a.tag_ids.length === b.tag_ids.length &&
  a.tag_ids.every((id) => b.tag_ids.includes(id));

export interface GuidelineEditorProps {
  /** null = a new guideline. */
  guideline: Guideline | null;
  seed?: Partial<EditorDraft>;
  onDirtyChange: (dirty: boolean) => void;
  onSaved: (g: Guideline, created: boolean) => void;
  onDeleted: () => void;
  /** Leave the "new" form (no guideline selected). */
  onCancelNew: () => void;
}

/** Form of one guideline. Remount (key) it when the selection changes. */
export function GuidelineEditor({ guideline, seed, onDirtyChange, onSaved, onDeleted, onCancelNew }: GuidelineEditorProps) {
  const { t } = useT();
  const lt = useLocalT(messages);
  const baseline = useMemo(() => draftOf(guideline, seed), [guideline, seed]);
  const [draft, setDraft] = useState<EditorDraft>(baseline);
  const [touched, setTouched] = useState({ title: false, body: false, tags: false });
  const [confirmDelete, setConfirmDelete] = useState(false);

  const isNew = guideline === null;
  const dirty = isNew ? draft.title.trim() !== "" || draft.body.trim() !== "" || !sameDraft(draft, baseline) : !sameDraft(draft, baseline);
  useEffect(() => {
    onDirtyChange(dirty);
  }, [dirty, onDirtyChange]);
  useEffect(() => () => onDirtyChange(false), [onDirtyChange]);

  // A toggle made from the list must not look like an unsaved edit here.
  const enabledFromServer = guideline?.enabled;
  useEffect(() => {
    if (enabledFromServer !== undefined) setDraft((cur) => (cur.enabled === enabledFromServer ? cur : { ...cur, enabled: enabledFromServer }));
  }, [enabledFromServer]);

  const errors = {
    title: !draft.title.trim() ? lt("editor.err.title") : draft.title.trim().length > TITLE_MAX ? lt("editor.err.titleLong") : null,
    body: !draft.body.trim() ? lt("editor.err.body") : null,
    tags: draft.scope === "tags" && draft.tag_ids.length === 0 ? lt("editor.err.tags") : null,
  };
  const valid = !errors.title && !errors.body && !errors.tags;

  const create = useApiMutation("guideline_create");
  const update = useApiMutation("guideline_update");
  const remove = useApiMutation("guideline_delete");
  const saving = create.isPending || update.isPending;

  const patch = (change: Partial<EditorDraft>) => setDraft((d) => ({ ...d, ...change }));

  const save = () => {
    if (!valid) {
      setTouched({ title: true, body: true, tags: true });
      return;
    }
    const input: GuidelineInput = {
      title: draft.title.trim(),
      body: draft.body.trim(),
      scope: draft.scope,
      enabled: draft.enabled,
      tag_ids: draft.scope === "tags" ? draft.tag_ids : [],
    };
    const onError = (e: unknown) => toast.error(lt("editor.saveFailed"), { description: errorMessage(e) });
    if (guideline) {
      update.mutate(
        { id: guideline.id, input },
        {
          onSuccess: (g) => {
            toast.success(lt("editor.saved"));
            onSaved(g, false);
          },
          onError,
        },
      );
    } else {
      create.mutate(
        { input },
        {
          onSuccess: (g) => {
            toast.success(lt("editor.created"));
            onSaved(g, true);
          },
          onError,
        },
      );
    }
  };

  useHotkey("mod+s", save, { allowInInputs: true, enabled: dirty && !saving });

  return (
    <form
      className="flex flex-col gap-5"
      onSubmit={(e) => {
        e.preventDefault();
        save();
      }}
    >
      <FormField
        label={lt("editor.field.title")}
        htmlFor="gl-title"
        required
        hint={lt("editor.field.titleHint")}
        error={touched.title ? errors.title : null}
      >
        <Input
          id="gl-title"
          value={draft.title}
          maxLength={TITLE_MAX + 20}
          onChange={(e) => patch({ title: e.target.value })}
          onBlur={() => setTouched((x) => ({ ...x, title: true }))}
          placeholder={lt("editor.field.titlePlaceholder")}
          invalid={touched.title && !!errors.title}
        />
      </FormField>

      <FormField
        label={lt("editor.field.body")}
        htmlFor="gl-body"
        required
        hint={lt("editor.field.bodyHint")}
        error={touched.body ? errors.body : null}
        aside={<span className="text-xs text-fg-subtle tabular">{lt("editor.chars", { count: draft.body.length })}</span>}
      >
        <Textarea
          id="gl-body"
          value={draft.body}
          rows={9}
          onChange={(e) => patch({ body: e.target.value })}
          onBlur={() => setTouched((x) => ({ ...x, body: true }))}
          placeholder={lt("editor.field.bodyPlaceholder")}
          invalid={touched.body && !!errors.body}
          className="min-h-48"
        />
      </FormField>

      <FormField
        label={lt("editor.field.scope")}
        hint={draft.scope === "global" ? lt("editor.scope.globalHint") : lt("editor.scope.tagsHint")}
        error={touched.tags ? errors.tags : null}
      >
        <div className="flex flex-col gap-2.5">
          <SegmentedControl<GuidelineScope>
            aria-label={lt("editor.field.scope")}
            value={draft.scope}
            onValueChange={(scope) => patch({ scope })}
            options={[
              { value: "global", label: lt("editor.scope.global") },
              { value: "tags", label: lt("editor.scope.tags") },
            ]}
            className="self-start"
          />
          {draft.scope === "tags" ? (
            <TagPicker
              value={draft.tag_ids}
              onChange={(ids) => {
                patch({ tag_ids: ids });
                setTouched((x) => ({ ...x, tags: true }));
              }}
              placeholder={lt("editor.tags.add")}
            />
          ) : null}
        </div>
      </FormField>

      <Switch
        checked={draft.enabled}
        onCheckedChange={(enabled) => patch({ enabled })}
        label={lt("editor.enabled")}
        description={lt("editor.enabledHint")}
      />

      <div className="sticky bottom-0 -mx-1 flex items-center gap-2 border-t border-border bg-bg/95 px-1 py-3 backdrop-blur">
        {!isNew ? (
          <Button variant="danger-soft" icon={<Trash2 />} onClick={() => setConfirmDelete(true)}>
            {lt("editor.delete")}
          </Button>
        ) : null}
        <span className="flex-1 text-sm text-pending-fg" aria-live="polite">
          {dirty && !isNew ? lt("editor.dirty") : null}
        </span>
        {isNew ? (
          <Button variant="ghost" onClick={onCancelNew}>
            {t("common.cancel")}
          </Button>
        ) : dirty ? (
          <Button variant="ghost" icon={<Undo2 />} onClick={() => { setDraft(baseline); setTouched({ title: false, body: false, tags: false }); }}>
            {lt("editor.revert")}
          </Button>
        ) : null}
        <Button type="submit" variant="primary" loading={saving} disabled={!dirty} icon={<Save />} shortcut={modKey("S")}>
          {isNew ? lt("editor.create") : lt("editor.save")}
        </Button>
      </div>

      {guideline ? (
        <ConfirmDialog
          open={confirmDelete}
          onOpenChange={setConfirmDelete}
          title={lt("delete.title", { title: guideline.title })}
          description={lt("delete.body")}
          confirmLabel={lt("delete.confirm")}
          onConfirm={async () => {
            try {
              await remove.mutateAsync({ id: guideline.id });
            } catch (e) {
              toast.error(t("common.deleteError"), { description: errorMessage(e) });
              throw e;
            }
            toast.success(lt("delete.done"));
            onDeleted();
          }}
        />
      ) : null}
    </form>
  );
}
