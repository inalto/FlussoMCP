import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { RadioGroup } from "radix-ui";
import { AlertTriangle, ArrowLeft, Check, CircleCheck, CircleX, ExternalLink, Eye, EyeOff, FolderOpen, FolderPlus, Link2, Loader2, PlugZap, ShieldCheck, ShieldAlert, Unplug } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT, useLocalT } from "@/i18n";
import { errorMessage, invoke } from "@/lib/api";
import { useApiMutation, useCategories, useFolders } from "@/lib/api/hooks";
import { openExternal } from "@/lib/clipboard";
import type { Category, ConnectionTestResult, Folder, FolderAccess, FolderCredential, FolderInput, FolderProvider } from "@/lib/api/types";
import { Button, ConfirmDialog, CopyButton, Dialog, FormField, Input, Select, Switch, TagPicker, toast } from "@/components/ui";
import { CategoryDialog } from "./CategoryDialog";
import { PROVIDER_ICONS, lastSegment } from "./helpers";
import { foldersMessages, type FoldersKey } from "./messages";

const NEW_CATEGORY = "__new";
const ABS_PATH_RE = /^([a-zA-Z]:[\\/]|\\\\|\/)/;

type OAuthState =
  | { status: "idle" }
  | { status: "starting" }
  | { status: "waiting"; flowId: string; authUrl: string }
  | { status: "connected"; flowId: string; email: string | null }
  | { status: "error"; message: string };

type TestState =
  | { status: "idle" }
  | { status: "running" }
  | { status: "done"; result: ConnectionTestResult; key: string }
  | { status: "error"; message: string; key: string };

interface FormState {
  provider: FolderProvider;
  categoryId: string;
  name: string;
  nameTouched: boolean;
  access: FolderAccess;
  enabled: boolean;
  tags: string[];
  path: string;
  url: string;
  username: string;
  password: string;
  rootPath: string;
  clientId: string;
  clientSecret: string;
  rootFolderId: string;
}

const emptyForm = (provider: FolderProvider, categoryId: string): FormState => ({
  provider,
  categoryId,
  name: "",
  nameTouched: false,
  access: "read",
  enabled: true,
  tags: [],
  path: "",
  url: "",
  username: "",
  password: "",
  rootPath: "/",
  clientId: "",
  clientSecret: "",
  rootFolderId: "root",
});

function fromFolder(f: Folder): FormState {
  const base: FormState = { ...emptyForm(f.provider, f.category_id), name: f.name, nameTouched: true, access: f.access, enabled: f.enabled, tags: f.tag_ids };
  if (f.provider === "local") return { ...base, path: f.config.path };
  if (f.provider === "webdav") return { ...base, url: f.config.base_url, username: f.config.username, rootPath: f.config.root_path || "/" };
  return { ...base, clientId: f.config.client_id, rootFolderId: f.config.root_folder_id || "root" };
}

function normalizeRoot(v: string): string {
  const trimmed = v.trim();
  if (!trimmed) return "/";
  return trimmed.startsWith("/") ? trimmed : `/${trimmed}`;
}

function toInput(f: FormState, gdriveEmail: string | null): FolderInput {
  const base = { category_id: f.categoryId, name: f.name.trim(), access: f.access, enabled: f.enabled, tag_ids: f.tags };
  if (f.provider === "local") return { ...base, provider: "local", config: { path: f.path.trim() } };
  if (f.provider === "webdav") {
    return { ...base, provider: "webdav", config: { base_url: f.url.trim().replace(/\/+$/, ""), username: f.username.trim(), root_path: normalizeRoot(f.rootPath) } };
  }
  return { ...base, provider: "gdrive", config: { client_id: f.clientId.trim(), root_folder_id: f.rootFolderId.trim() || "root", account_email: gdriveEmail } };
}

const parseUrl = (v: string): URL | null => {
  try {
    const u = new URL(v.trim());
    return u.protocol === "https:" || u.protocol === "http:" ? u : null;
  } catch {
    return null;
  }
};

type FieldKey = "category" | "name" | "path" | "url" | "username" | "password" | "root" | "clientId" | "clientSecret" | "connect";

export interface FolderDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Folder being edited; null = new. */
  folder: Folder | null;
  /** Provider chosen beforehand (skips the picker). */
  initialProvider?: FolderProvider | null;
  /** Category preselected when adding from a category header. */
  initialCategoryId?: string | null;
}

/** Add / edit a folder, with one guided flow per provider. */
export function FolderDialog({ open, onOpenChange, folder, initialProvider, initialCategoryId }: FolderDialogProps) {
  const { t } = useT();
  const lt = useLocalT(foldersMessages);
  const { data: categories = [] } = useCategories();
  const { data: folders = [] } = useFolders();
  const create = useApiMutation("folder_create");
  const update = useApiMutation("folder_update");

  const isEdit = !!folder;
  const [step, setStep] = useState<"type" | "form">("form");
  const [form, setForm] = useState<FormState>(() => emptyForm("local", ""));
  const [initial, setInitial] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const [touched, setTouched] = useState<Set<FieldKey>>(new Set());
  const [showPass, setShowPass] = useState(false);
  const [browsing, setBrowsing] = useState(false);
  const [oauth, setOauth] = useState<OAuthState>({ status: "idle" });
  const [test, setTest] = useState<TestState>({ status: "idle" });
  const [discardOpen, setDiscardOpen] = useState(false);
  const [categoryOpen, setCategoryOpen] = useState(false);
  const testSeq = useRef(0);
  const oauthRef = useRef<OAuthState>(oauth);
  oauthRef.current = oauth;

  const cancelFlow = () => {
    const current = oauthRef.current;
    if (current.status === "waiting") void invoke("gdrive_oauth_cancel", { flow_id: current.flowId }).catch(() => undefined);
  };

  // Reset every time the dialog opens; abandon any pending OAuth flow when it closes.
  useEffect(() => {
    if (!open) {
      cancelFlow();
      return;
    }
    testSeq.current += 1;
    const firstCategory = categories[0]?.id ?? "";
    let next: FormState;
    if (folder) {
      next = fromFolder(folder);
      setStep("form");
    } else if (initialProvider) {
      next = emptyForm(initialProvider, initialCategoryId ?? firstCategory);
      setStep("form");
    } else {
      next = emptyForm("local", initialCategoryId ?? firstCategory);
      setStep("type");
    }
    setForm(next);
    setInitial(JSON.stringify(next));
    setSubmitted(false);
    setTouched(new Set());
    setShowPass(false);
    setBrowsing(false);
    setOauth({ status: "idle" });
    setTest({ status: "idle" });
    setDiscardOpen(false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  useEffect(() => () => cancelFlow(), []);

  // A category created from inside this dialog becomes the selection.
  useEffect(() => {
    if (open && !form.categoryId && categories[0]) setForm((f) => ({ ...f, categoryId: categories[0].id }));
  }, [open, form.categoryId, categories]);

  const set = <K extends keyof FormState>(key: K, value: FormState[K]) => setForm((f) => ({ ...f, [key]: value }));
  const touch = (key: FieldKey) => setTouched((s) => (s.has(key) ? s : new Set(s).add(key)));
  const dirty = JSON.stringify(form) !== initial || oauth.status === "connected";

  const choose = (provider: FolderProvider) => {
    setForm((f) => ({ ...emptyForm(provider, f.categoryId), tags: f.tags }));
    setTest({ status: "idle" });
    setOauth({ status: "idle" });
    setStep("form");
  };

  const uniqueName = (base: string) => {
    const taken = new Set(folders.map((f) => f.name.toLowerCase()));
    if (!base || !taken.has(base.toLowerCase())) return base;
    let n = 2;
    while (taken.has(`${base} ${n}`.toLowerCase())) n += 1;
    return `${base} ${n}`;
  };

  // ---------------------------------------------------------------- derived state
  const storedGdrive = folder?.provider === "gdrive" && !!folder.secret_ref && folder.config.client_id === form.clientId.trim();
  const gdriveConnected = oauth.status === "connected" || storedGdrive;
  const gdriveEmail = oauth.status === "connected" ? oauth.email : storedGdrive && folder?.provider === "gdrive" ? (folder.config.account_email ?? null) : null;
  const storedPassword = folder?.provider === "webdav" && !!folder.secret_ref;
  const urlObj = parseUrl(form.url);

  const errors = useMemo(() => {
    const e: Partial<Record<FieldKey, string>> = {};
    const name = form.name.trim();
    if (!form.categoryId) e.category = lt("v.category");
    if (!name) e.name = lt("v.name");
    else if (folders.some((x) => x.id !== folder?.id && x.name.toLowerCase() === name.toLowerCase())) e.name = lt("v.nameDup");
    if (form.provider === "local") {
      if (!form.path.trim()) e.path = lt("v.path");
      else if (!ABS_PATH_RE.test(form.path.trim())) e.path = lt("v.pathAbs");
    }
    if (form.provider === "webdav") {
      if (!urlObj) e.url = lt("v.url");
      if (!form.username.trim()) e.username = lt("v.username");
      if (!form.password && !storedPassword) e.password = lt("v.password");
      if (form.rootPath.trim() && !form.rootPath.trim().startsWith("/")) e.root = lt("v.root");
    }
    if (form.provider === "gdrive") {
      if (!form.clientId.trim()) e.clientId = lt("v.clientId");
      if (!gdriveConnected) e.connect = lt("v.connect");
    }
    return e;
  }, [form, folders, folder?.id, gdriveConnected, lt, storedPassword, urlObj]);

  const err = (key: FieldKey) => (submitted || touched.has(key) ? errors[key] : undefined);

  // ---------------------------------------------------------------- native pickers and OAuth
  const browse = async () => {
    setBrowsing(true);
    try {
      const picked = await invoke("pick_directory", { title: lt("f.path") });
      if (picked) {
        setForm((f) => ({ ...f, path: picked, name: f.nameTouched ? f.name : uniqueName(lastSegment(picked)) }));
        touch("path");
      }
    } catch (e) {
      toast.error(t("common.loadError"), { description: errorMessage(e) });
    } finally {
      setBrowsing(false);
    }
  };

  const secretOk = !!form.clientSecret.trim();
  const connect = async () => {
    if (!form.clientId.trim() || !secretOk) {
      setSubmitted(true);
      touch("clientId");
      touch("clientSecret");
      return;
    }
    setOauth({ status: "starting" });
    let flowId = "";
    try {
      const started = await invoke("gdrive_oauth_start", { client_id: form.clientId.trim(), client_secret: form.clientSecret.trim() });
      flowId = started.flow_id;
      setOauth({ status: "waiting", flowId, authUrl: started.auth_url });
      const done = await invoke("gdrive_oauth_complete", { flow_id: flowId });
      setOauth((cur) => (cur.status === "waiting" && cur.flowId === flowId ? { status: "connected", flowId, email: done.account_email } : cur));
      setForm((f) => ({ ...f, clientSecret: "", name: f.nameTouched ? f.name : uniqueName(done.account_email ? `Drive ${done.account_email.split("@")[0]}` : "Google Drive") }));
      setTest({ status: "idle" });
    } catch (e) {
      const code = (e as { code?: string }).code;
      setOauth((cur) => {
        if (flowId && cur.status !== "waiting") return cur; // cancelled by the user meanwhile
        return code === "cancelled" ? { status: "idle" } : { status: "error", message: errorMessage(e) };
      });
    }
  };

  const cancelConnect = () => {
    cancelFlow();
    setOauth({ status: "idle" });
  };

  // ---------------------------------------------------------------- credentials and test
  const credential = (): FolderCredential | null => {
    if (form.provider === "webdav" && form.password) return { type: "password", password: form.password };
    if (form.provider === "gdrive" && oauth.status === "connected") return { type: "gdrive_flow", flow_id: oauth.flowId };
    return null;
  };

  const testKey = JSON.stringify([form.provider, form.path, form.url, form.username, form.password, form.rootPath, form.clientId, form.rootFolderId, form.access, gdriveConnected]);
  const testBlock: FoldersKey | null =
    form.provider === "local"
      ? errors.path
        ? "test.needPath"
        : null
      : form.provider === "webdav"
        ? errors.url || errors.username || errors.password
          ? "test.needCreds"
          : null
        : !gdriveConnected
          ? "test.needConnect"
          : null;

  const runTest = async () => {
    const seq = ++testSeq.current;
    setTest({ status: "running" });
    try {
      const result = await invoke("folder_test_settings", {
        input: toInput({ ...form, name: form.name.trim() || "test", categoryId: form.categoryId || "test" }, gdriveEmail),
        credential: credential(),
        folder_id: folder?.id ?? null,
      });
      if (seq === testSeq.current) setTest({ status: "done", result, key: testKey });
    } catch (e) {
      if (seq === testSeq.current) setTest({ status: "error", message: errorMessage(e), key: testKey });
    }
  };

  // ---------------------------------------------------------------- save
  const saving = create.isPending || update.isPending;
  const save = () => {
    setSubmitted(true);
    if (Object.keys(errors).length > 0) {
      requestAnimationFrame(() => document.querySelector<HTMLElement>("#folder-form [aria-invalid=true]")?.focus());
      return;
    }
    const input = toInput(form, gdriveEmail);
    const cred = credential();
    const fail = (e: unknown) => toast.error(lt("save.failed"), { description: errorMessage(e) });
    const done = (saved: Folder, isNew: boolean) => {
      toast.success(isNew ? lt("save.added", { name: saved.name }) : lt("save.updated", { name: saved.name }));
      onOpenChange(false);
    };
    if (folder) update.mutate({ id: folder.id, input, credential: cred }, { onSuccess: (s) => done(s, false), onError: fail });
    else create.mutate({ input, credential: cred }, { onSuccess: (s) => done(s, true), onError: fail });
  };

  const requestClose = () => {
    if (saving) return;
    if (dirty && step === "form") setDiscardOpen(true);
    else onOpenChange(false);
  };

  const stale = (test.status === "done" || test.status === "error") && test.key !== testKey;
  const title = folder ? lt("dlg.editTitle", { name: folder.name }) : step === "type" ? lt("dlg.pickTitle") : lt("dlg.addTitle");

  return (
    <>
      <Dialog
        open={open}
        onOpenChange={(o) => (o ? onOpenChange(true) : requestClose())}
        size="lg"
        icon={<FolderPlus />}
        title={title}
        description={!folder && step === "type" ? lt("dlg.pickBody") : undefined}
        dismissOnOutside={step === "type"}
        footerStart={
          step === "form" && !folder ? (
            <button type="button" onClick={() => setStep("type")} className="inline-flex items-center gap-1 rounded text-fg-muted hover:text-fg">
              <ArrowLeft className="size-3.5" />
              {lt("dlg.changeType")}
            </button>
          ) : null
        }
        footer={
          step === "form" ? (
            <>
              <Button variant="secondary" onClick={requestClose} disabled={saving}>
                {t("common.cancel")}
              </Button>
              <Button variant="primary" type="submit" form="folder-form" loading={saving} icon={<Check />}>
                {isEdit ? lt("save.update") : lt("save.add")}
              </Button>
            </>
          ) : (
            <Button variant="secondary" onClick={requestClose}>
              {t("common.cancel")}
            </Button>
          )
        }
      >
        {step === "type" ? (
          <ProviderChoice onPick={choose} />
        ) : (
          <form
            id="folder-form"
            noValidate
            className="flex flex-col gap-5"
            onSubmit={(e) => {
              e.preventDefault();
              save();
            }}
          >
            <ProviderBanner provider={form.provider} />

            {form.provider === "local" ? (
              <FormField label={lt("f.path")} htmlFor="folder-path" required error={err("path")} hint={lt("f.path.hint")}>
                <div className="flex gap-2">
                  <Input
                    id="folder-path"
                    autoFocus={!isEdit}
                    mono
                    className="flex-1"
                    value={form.path}
                    invalid={!!err("path")}
                    placeholder={lt("f.path.placeholder")}
                    spellCheck={false}
                    autoComplete="off"
                    onChange={(e) => {
                      const path = e.target.value;
                      setForm((f) => ({ ...f, path, name: f.nameTouched ? f.name : lastSegment(path) }));
                    }}
                    onBlur={() => touch("path")}
                  />
                  <Button variant="secondary" icon={<FolderOpen />} loading={browsing} onClick={() => void browse()}>
                    {browsing ? lt("f.path.browsing") : lt("f.path.browse")}
                  </Button>
                </div>
              </FormField>
            ) : null}

            {form.provider === "webdav" ? (
              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                <FormField className="sm:col-span-2" label={lt("f.url")} htmlFor="folder-url" required error={err("url")} hint={lt("f.url.hint")}>
                  <Input
                    id="folder-url"
                    autoFocus={!isEdit}
                    mono
                    type="url"
                    value={form.url}
                    invalid={!!err("url")}
                    placeholder={lt("f.url.placeholder")}
                    spellCheck={false}
                    autoComplete="off"
                    onChange={(e) => set("url", e.target.value)}
                    onBlur={() => touch("url")}
                  />
                  <UrlHelper url={form.url} username={form.username} onApply={(v) => set("url", v)} />
                </FormField>
                <FormField label={lt("f.username")} htmlFor="folder-user" required error={err("username")}>
                  <Input id="folder-user" value={form.username} invalid={!!err("username")} autoComplete="off" spellCheck={false} onChange={(e) => set("username", e.target.value)} onBlur={() => touch("username")} />
                </FormField>
                <FormField label={lt("f.password")} htmlFor="folder-pass" required={!storedPassword} error={err("password")} hint={storedPassword ? lt("f.password.keep") : undefined}>
                  <Input
                    id="folder-pass"
                    type={showPass ? "text" : "password"}
                    value={form.password}
                    invalid={!!err("password")}
                    autoComplete="new-password"
                    spellCheck={false}
                    placeholder={storedPassword ? "••••••••" : undefined}
                    onChange={(e) => set("password", e.target.value)}
                    onBlur={() => touch("password")}
                    trailing={
                      <button
                        type="button"
                        onClick={() => setShowPass((s) => !s)}
                        aria-label={showPass ? lt("f.password.hide") : lt("f.password.show")}
                        aria-pressed={showPass}
                        className="flex size-6 items-center justify-center rounded text-fg-subtle hover:bg-surface-hover hover:text-fg"
                      >
                        {showPass ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
                      </button>
                    }
                  />
                </FormField>
                {!storedPassword ? <p className="text-sm text-fg-subtle sm:col-span-2 sm:-mt-2">{lt("f.password.hint")}</p> : null}
                {urlObj?.protocol === "http:" ? (
                  <p className="flex items-start gap-2 rounded-md bg-pending-soft px-3 py-2 text-sm text-pending-fg sm:col-span-2">
                    <AlertTriangle className="mt-0.5 size-3.5 shrink-0" />
                    {lt("f.url.http")}
                  </p>
                ) : null}
                <FormField className="sm:col-span-2" label={lt("f.root")} htmlFor="folder-root" error={err("root")} hint={lt("f.root.hint")}>
                  <Input id="folder-root" mono value={form.rootPath} invalid={!!err("root")} spellCheck={false} onChange={(e) => set("rootPath", e.target.value)} onBlur={() => touch("root")} />
                </FormField>
              </div>
            ) : null}

            {form.provider === "gdrive" ? (
              <GdriveSection
                form={form}
                set={set}
                err={err}
                touch={touch}
                connected={gdriveConnected}
                email={gdriveEmail}
                oauth={oauth}
                onConnect={() => void connect()}
                onCancel={cancelConnect}
                needsSecret={!secretOk}
                connectError={err("connect")}
              />
            ) : null}

            <hr className="border-border" />

            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <FormField label={lt("f.category")} htmlFor="folder-category" required error={err("category")}>
                <Select
                  id="folder-category"
                  value={form.categoryId || undefined}
                  invalid={!!err("category")}
                  placeholder={lt("v.category")}
                  onValueChange={(v) => (v === NEW_CATEGORY ? setCategoryOpen(true) : set("categoryId", v))}
                  options={[...categories.map((c) => ({ value: c.id, label: c.name })), { value: NEW_CATEGORY, label: lt("f.category.new") }]}
                />
              </FormField>
              <FormField label={lt("f.name")} htmlFor="folder-name" required error={err("name")} hint={lt("f.name.hint")}>
                <Input
                  id="folder-name"
                  value={form.name}
                  invalid={!!err("name")}
                  placeholder={lt("f.name.placeholder")}
                  autoComplete="off"
                  onChange={(e) => setForm((f) => ({ ...f, name: e.target.value, nameTouched: true }))}
                  onBlur={() => touch("name")}
                />
              </FormField>
            </div>

            <AccessChoice value={form.access} onChange={(v) => set("access", v)} />

            <FormField label={lt("f.tags")} hint={lt("f.tags.hint")}>
              <TagPicker value={form.tags} onChange={(ids) => set("tags", ids)} />
            </FormField>

            <Switch checked={form.enabled} onCheckedChange={(v) => set("enabled", v)} label={lt("f.enabled")} description={lt("f.enabled.hint")} />

            <TestPanel
              state={test}
              stale={stale}
              disabledHint={testBlock ? lt(testBlock) : null}
              onRun={() => void runTest()}
            />
          </form>
        )}
      </Dialog>

      <ConfirmDialog
        open={discardOpen}
        onOpenChange={setDiscardOpen}
        title={lt("discard.title")}
        description={lt("discard.body")}
        confirmLabel={lt("discard.confirm")}
        onConfirm={() => {
          setDiscardOpen(false);
          onOpenChange(false);
        }}
      />

      <CategoryDialog
        open={categoryOpen}
        onOpenChange={setCategoryOpen}
        category={null}
        existing={categories as Category[]}
        onSaved={(c) => setForm((f) => ({ ...f, categoryId: c.id }))}
      />
    </>
  );
}

// -------------------------------------------------------------------------------------------
// Provider choice and banner
// -------------------------------------------------------------------------------------------

export function ProviderChoice({ onPick }: { onPick: (p: FolderProvider) => void }) {
  const lt = useLocalT(foldersMessages);
  const items: FolderProvider[] = ["local", "webdav", "gdrive"];
  return (
    <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
      {items.map((p) => {
        const Icon = PROVIDER_ICONS[p];
        return (
          <button
            key={p}
            type="button"
            onClick={() => onPick(p)}
            className="flex flex-col items-start gap-3 rounded-xl border border-border bg-surface p-4 text-left shadow-xs transition-[border-color,background-color] hover:border-primary/50 hover:bg-surface-hover focus-visible:border-primary"
          >
            <span className="flex size-10 items-center justify-center rounded-lg bg-primary-soft text-primary-soft-fg">
              <Icon className="size-5" />
            </span>
            <span>
              <span className="block font-display text-md font-bold text-fg">{lt(`provider.${p}` as FoldersKey)}</span>
              <span className="mt-0.5 block text-sm text-fg-subtle">{lt(`provider.${p}Hint` as FoldersKey)}</span>
            </span>
          </button>
        );
      })}
    </div>
  );
}

function ProviderBanner({ provider }: { provider: FolderProvider }) {
  const lt = useLocalT(foldersMessages);
  const Icon = PROVIDER_ICONS[provider];
  return (
    <div className="flex items-center gap-3 rounded-lg border border-border bg-surface-2 px-3 py-2.5">
      <span className="flex size-8 items-center justify-center rounded-lg bg-primary-soft text-primary-soft-fg">
        <Icon className="size-4" />
      </span>
      <div className="min-w-0">
        <p className="text-base font-medium text-fg">{lt(`provider.${provider}` as FoldersKey)}</p>
        <p className="truncate text-sm text-fg-subtle">{lt(`provider.${provider}Hint` as FoldersKey)}</p>
      </div>
    </div>
  );
}

/** Suggests the standard Nextcloud WebDAV address from a bare server URL. */
function UrlHelper({ url, username, onApply }: { url: string; username: string; onApply: (v: string) => void }) {
  const lt = useLocalT(foldersMessages);
  const parsed = parseUrl(url);
  if (!parsed || !username.trim() || /\/remote\.php\//.test(parsed.pathname)) return null;
  const suggestion = `${parsed.origin}${parsed.pathname.replace(/\/+$/, "")}/remote.php/dav/files/${encodeURIComponent(username.trim())}`;
  return (
    <button
      type="button"
      onClick={() => onApply(suggestion)}
      className="mt-1.5 inline-flex max-w-full items-center gap-1.5 rounded-md bg-info-soft px-2 py-1 text-left text-xs font-medium text-info-fg hover:brightness-95"
    >
      <Link2 className="size-3 shrink-0" />
      <span className="truncate">{lt("f.url.suggest", { url: suggestion })}</span>
    </button>
  );
}

// -------------------------------------------------------------------------------------------
// Access choice
// -------------------------------------------------------------------------------------------

export function AccessChoice({ value, onChange }: { value: FolderAccess; onChange: (v: FolderAccess) => void }) {
  const lt = useLocalT(foldersMessages);
  const options: { value: FolderAccess; icon: ReactNode }[] = [
    { value: "read", icon: <ShieldCheck className="size-4" /> },
    { value: "read_write", icon: <ShieldAlert className="size-4" /> },
  ];
  return (
    <FormField label={lt("f.access")}>
      <RadioGroup.Root value={value} onValueChange={(v) => onChange(v as FolderAccess)} aria-label={lt("f.access")} className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        {options.map((o) => (
          <RadioGroup.Item
            key={o.value}
            value={o.value}
            className={cn(
              "flex flex-col items-start gap-1.5 rounded-lg border border-border bg-surface p-3 text-left transition-colors hover:bg-surface-hover",
              "focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-primary/30",
              "data-[state=checked]:border-primary data-[state=checked]:bg-primary-soft/60",
            )}
          >
            <span className="flex w-full items-center gap-2 text-base font-medium text-fg">
              <span className={cn("text-fg-muted", value === o.value && "text-primary")}>{o.icon}</span>
              {lt(`access.${o.value}` as FoldersKey)}
              <span className="ml-auto flex size-4 items-center justify-center rounded-full border border-border-strong data-[state=checked]:border-primary" data-state={value === o.value ? "checked" : "unchecked"}>
                <RadioGroup.Indicator>
                  <span className="block size-2 rounded-full bg-primary" />
                </RadioGroup.Indicator>
              </span>
            </span>
            <span className="text-sm text-fg-subtle">{lt(`access.${o.value}Hint` as FoldersKey)}</span>
          </RadioGroup.Item>
        ))}
      </RadioGroup.Root>
    </FormField>
  );
}

// -------------------------------------------------------------------------------------------
// Google Drive
// -------------------------------------------------------------------------------------------

interface GdriveSectionProps {
  form: FormState;
  set: <K extends keyof FormState>(key: K, value: FormState[K]) => void;
  err: (k: FieldKey) => string | undefined;
  touch: (k: FieldKey) => void;
  connected: boolean;
  email: string | null;
  oauth: OAuthState;
  needsSecret: boolean;
  connectError?: string;
  onConnect: () => void;
  onCancel: () => void;
}

function GdriveSection({ form, set, err, touch, connected, email, oauth, needsSecret, connectError, onConnect, onCancel }: GdriveSectionProps) {
  const lt = useLocalT(foldersMessages);
  const busy = oauth.status === "starting" || oauth.status === "waiting";
  return (
    <div className="flex flex-col gap-4">
      <details className="group rounded-lg border border-border bg-surface-2 px-3.5 py-2.5 open:pb-3">
        <summary className="cursor-pointer text-base font-medium text-fg select-none">{lt("g.guideTitle")}</summary>
        <ol className="mt-2 list-decimal space-y-1 pl-5 text-sm text-fg-muted">
          <li>{lt("g.step1")}</li>
          <li>{lt("g.step2")}</li>
          <li>{lt("g.step3")}</li>
          <li>{lt("g.step4")}</li>
        </ol>
        <button
          type="button"
          onClick={() => void openExternal("https://console.cloud.google.com/apis/credentials")}
          className="mt-2 inline-flex items-center gap-1 rounded text-sm font-medium text-primary underline-offset-2 hover:underline"
        >
          {lt("g.openConsole")}
          <ExternalLink className="size-3" />
        </button>
      </details>

      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <FormField label={lt("f.clientId")} htmlFor="folder-client-id" required error={err("clientId")}>
          <Input
            id="folder-client-id"
            autoFocus
            mono
            value={form.clientId}
            invalid={!!err("clientId")}
            placeholder={lt("f.clientId.placeholder")}
            spellCheck={false}
            autoComplete="off"
            onChange={(e) => set("clientId", e.target.value)}
            onBlur={() => touch("clientId")}
          />
        </FormField>
        <FormField label={lt("f.clientSecret")} htmlFor="folder-client-secret" hint={lt("f.clientSecret.hint")}>
          <Input
            id="folder-client-secret"
            mono
            type="password"
            value={form.clientSecret}
            autoComplete="new-password"
            spellCheck={false}
            onChange={(e) => set("clientSecret", e.target.value)}
          />
        </FormField>
        <FormField className="sm:col-span-2" label={lt("f.rootFolder")} htmlFor="folder-root-id" hint={lt("f.rootFolder.hint")}>
          <Input id="folder-root-id" mono value={form.rootFolderId} spellCheck={false} onChange={(e) => set("rootFolderId", e.target.value)} />
        </FormField>
      </div>

      <div
        className={cn(
          "rounded-lg border p-3.5",
          connected ? "border-success-border bg-success-soft" : oauth.status === "error" ? "border-danger-border bg-danger-soft" : "border-border bg-surface-2",
          !connected && connectError ? "border-danger" : null,
        )}
        aria-live="polite"
      >
        {connected ? (
          <div className="flex items-center gap-3 text-success-fg">
            <CircleCheck className="size-5 shrink-0" />
            <div className="min-w-0 flex-1">
              <p className="text-base font-medium">{lt("g.connected")}</p>
              <p className="truncate text-sm opacity-90">{email ? lt("g.connectedAs", { email }) : lt("g.connectedNoEmail")}</p>
            </div>
            <Button variant="secondary" size="sm" icon={<Unplug />} onClick={onConnect} disabled={needsSecret} title={needsSecret ? lt("g.secretNeeded") : undefined}>
              {lt("g.reconnect")}
            </Button>
          </div>
        ) : oauth.status === "waiting" || oauth.status === "starting" ? (
          <div className="flex items-start gap-3">
            <Loader2 className="mt-0.5 size-5 shrink-0 animate-spin text-primary" />
            <div className="min-w-0 flex-1">
              <p className="text-base font-medium text-fg">{lt("g.waiting")}</p>
              <p className="text-sm text-fg-subtle">{lt("g.waitingBody")}</p>
              {oauth.status === "waiting" ? (
                <p className="mt-1.5 flex flex-wrap items-center gap-1 text-sm text-fg-subtle">
                  {lt("g.fallback")}
                  <button type="button" onClick={() => void openExternal(oauth.authUrl)} className="rounded font-medium text-primary underline-offset-2 hover:underline">
                    {lt("g.fallbackLink")}
                  </button>
                  <CopyButton value={oauth.authUrl} size="xs" />
                </p>
              ) : null}
            </div>
            <Button variant="secondary" size="sm" onClick={onCancel} disabled={oauth.status === "starting"}>
              {lt("g.cancel")}
            </Button>
          </div>
        ) : (
          <div className="flex items-center gap-3">
            <Link2 className="size-5 shrink-0 text-fg-muted" />
            <div className="min-w-0 flex-1">
              {oauth.status === "error" ? (
                <>
                  <p className="text-base font-medium text-danger-fg">{lt("g.error")}</p>
                  <p className="selectable text-sm break-words text-danger-fg">{oauth.message}</p>
                </>
              ) : (
                <>
                  <p className="text-base font-medium text-fg">{lt("g.connect")}</p>
                  <p className="text-sm text-fg-subtle">{connectError ?? (needsSecret ? lt("g.needIds") : lt("g.scope"))}</p>
                </>
              )}
            </div>
            <Button variant="primary" size="sm" icon={<Link2 />} onClick={onConnect} disabled={busy}>
              {lt("g.connect")}
            </Button>
          </div>
        )}
      </div>
    </div>
  );
}

// -------------------------------------------------------------------------------------------
// Connection test
// -------------------------------------------------------------------------------------------

function TestPanel({ state, stale, disabledHint, onRun }: { state: TestState; stale: boolean; disabledHint: string | null; onRun: () => void }) {
  const lt = useLocalT(foldersMessages);
  const running = state.status === "running";
  return (
    <div className="rounded-lg border border-border bg-surface-2 p-3.5" aria-live="polite">
      <div className="flex items-center gap-3">
        <PlugZap className="size-4 shrink-0 text-fg-muted" />
        <div className="min-w-0 flex-1">
          <p className="text-base font-medium text-fg">{lt("test.title")}</p>
          <p className="text-sm text-fg-subtle">{running ? lt("test.running") : (disabledHint ?? lt("test.idle"))}</p>
        </div>
        <Button variant="secondary" icon={<PlugZap />} loading={running} disabled={!!disabledHint} onClick={onRun}>
          {state.status === "idle" || running ? lt("test.run") : lt("test.rerun")}
        </Button>
      </div>

      {state.status === "error" ? (
        <p role="alert" className="selectable mt-3 flex items-start gap-2 rounded-md bg-danger-soft px-3 py-2 text-sm text-danger-fg">
          <CircleX className="mt-0.5 size-4 shrink-0" />
          <span className="min-w-0 break-words">{state.message}</span>
        </p>
      ) : null}

      {state.status === "done" ? (
        <div className={cn("mt-3 rounded-md px-3 py-2.5", state.result.ok ? "bg-success-soft text-success-fg" : "bg-danger-soft text-danger-fg")}>
          <p className="flex items-center gap-2 text-sm font-medium">
            {state.result.ok ? <CircleCheck className="size-4 shrink-0" /> : <CircleX className="size-4 shrink-0" />}
            <span className="min-w-0 flex-1 break-words">{state.result.ok ? lt("test.ok") : lt("test.fail")}</span>
            {state.result.ok && state.result.latency_ms ? <span className="font-display text-xs tabular opacity-80">{lt("test.latency", { ms: state.result.latency_ms })}</span> : null}
          </p>
          <p className="selectable mt-0.5 pl-6 text-sm break-words opacity-90">{state.result.message}</p>
          {state.result.details.length > 0 ? (
            <ul className="selectable mt-1 space-y-0.5 pl-6 font-mono text-xs opacity-90">
              {state.result.details.map((d) => (
                <li key={d}>{d}</li>
              ))}
            </ul>
          ) : null}
        </div>
      ) : null}
      {stale ? <p className="mt-3 text-sm text-pending-fg">{lt("test.stale")}</p> : null}
    </div>
  );
}
