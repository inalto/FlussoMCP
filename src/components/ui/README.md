# FlussoMCP UI kit

Import everything from `@/components/ui`. Tokens live in `src/styles/index.css`: use the
semantic Tailwind classes (`bg-bg`, `bg-surface`, `bg-surface-2`, `text-fg`, `text-fg-muted`,
`text-fg-subtle`, `border-border`, `bg-primary`, `bg-primary-soft text-primary-soft-fg`,
`bg-pending-soft text-pending-fg`, `success`/`danger`/`info` + `-soft`/`-fg`), never raw hex.
Amber (`pending`) means "waiting / attention" only. Fonts: `font-display` (Space Grotesk) for
titles and numbers, default sans for text, `font-mono` for paths/hosts/keys. Sizes: `text-2xs …
text-3xl` (base 13.5px). Motion: `animate-fade-in`, `animate-pop-in`, `animate-slide-up`
(disabled by `prefers-reduced-motion`). All visible strings go through `useT()` / `useLocalT()`.

| Component | Main props | Notes |
|---|---|---|
| `Button` | `variant` primary·secondary·ghost·danger·danger-soft·pending·link, `size` xs·sm·md·lg, `icon`, `iconRight`, `loading`, `shortcut` ("A", "⇧A"), `asChild` | `shortcut` renders a Kbd hint inside the button |
| `IconButton` | `label` (required, a11y + tooltip), `icon`, `shortcut`, `size`, `variant`, `tooltipSide`, `noTooltip` | |
| `Input` | `leading`, `trailing`, `size` sm·md, `invalid`, `mono` | |
| `SearchInput` | `value`, `onValueChange`, `clearLabel` | Esc clears, then blurs |
| `Textarea` | `invalid`, `mono` | |
| `Select` | `value`, `onValueChange`, `options: {value,label,description?,icon?,disabled?}[]`, `placeholder`, `size`, `aria-label` | Radix Select; use a sentinel like `"__all"` for "any" |
| `Switch` | `checked`, `onCheckedChange`, `label?`, `description?`, `size` | |
| `Checkbox` | `checked` (bool or "indeterminate"), `onCheckedChange`, `label?`, `description?`, `stopPropagation` | |
| `SegmentedControl` | `value`, `onValueChange`, `options: {value,label,icon?,count?}[]`, `size`, `aria-label` | view switches |
| `Badge` | `tone` neutral·primary·pending·success·danger·info·outline, `size`, `icon`, `dot` | |
| `CountBadge` | `count`, `tone` neutral·pending·primary | hides at 0 |
| `StatusDot` | `tone`, `pulse` | |
| `TagChip` | `name`, `color`, `size`, `onRemove?`, `onClick?` | colored tint readable in both themes |
| `TagList` | `ids`, `tags`, `max`, `size` | resolves ids to chips, "+N" overflow |
| `TagPicker` | `value: string[]`, `onChange`, `allowCreate`, `showSelection`, `placeholder` | reads tags itself; creates tags inline; `TAG_COLORS` palette exported |
| `Tooltip` | `content`, `shortcut` ("mod+k"), `side`, `align` | wrap a single focusable child |
| `Dialog` | `open`, `onOpenChange`, `title`, `description`, `icon`, `size` sm·md·lg·xl, `footer`, `footerStart`, `flush`, `dismissOnOutside`, `closable`, `initialFocus` field·dialog | focuses the element marked `data-autofocus` (body or footer), else the first field of the body (`initialFocus="dialog"`: the dialog itself, for dialogs that open on their own); `closable={false}` hides ✕ and ignores Esc/outside clicks |
| `ConfirmDialog` | `open`, `onOpenChange`, `title`, `description`, `confirmLabel`, `destructive` (default true), `onConfirm` (may return a promise; stays open while running, stays open on throw) | AlertDialog, focus starts on Cancel |
| `Sheet` | `open`, `onOpenChange`, `title`, `description`, `footer`, `width` | right drawer |
| `DropdownMenu`, `DropdownMenuTrigger`, `DropdownMenuContent` (`align`, `side`), `DropdownMenuItem` (`icon`, `shortcut`, `destructive`, `description`, `onSelect`), `DropdownMenuCheckboxItem`, `DropdownMenuLabel`, `DropdownMenuSeparator`, `DropdownMenuSub` | | Radix |
| `Popover`, `PopoverTrigger`, `PopoverAnchor`, `PopoverContent` | | |
| `Tabs` | `value`, `onValueChange`, `items: {value,label,icon?,count?,countTone?}[]`; `TabsContent` for panels | underline style |
| `toast(opts)` / `toast.success/error/info(title, opts)` / `toast.dismiss(id)` | `title`, `description`, `tone`, `action: {label, onClick}` (e.g. Undo), `duration`, `id` (replace) | `<Toaster />` is mounted in App |
| `EmptyState` | `icon`, `title`, `description`, `actions`, `children`, `size` | |
| `ErrorState` | `error`, `onRetry` | |
| `Skeleton` | `className` | |
| `Kbd`, `KbdCombo` (`combo="mod+shift+p"`), `modKey("K")` | | mod = ⌘ on macOS, Ctrl elsewhere |
| `CopyButton` | `value`, `label?` (icon only without), `size`, `variant` | uses the Tauri clipboard plugin in the app |
| `CodeBlock` | `code`, `label`, `copy`, `maxHeight`, `wrap` | |
| `DiffView` | `diff` (unified text), `mode` unified·split, `wrap`, `limit` | line numbers + word highlights; `parseUnifiedDiff`, `makeUnifiedDiff(old,new,name)`, `DiffStat` |
| `PageHeader` | `title`, `description`, `actions`, `children` (tabs/filters row) | top of every page |
| `Card`, `Section` (`title`, `description`, `actions`, `card`) | | |
| `FormField` | `label`, `htmlFor`, `hint`, `error` (inline validation), `required`, `aside` | |
| `Spinner` | `className`, `label` | |

## Data and helpers for pages

- Data: `@/lib/api/hooks` — `useSettings`, `useTags`, `useMailAccounts`, `useCategories`, `useFolders`, `useTools`, `useAutoRules`, `useGuidelines`, `useGuidelinesPreview`, `useApiKeys`, `useActivity`, `useInfiniteActivity`, `useActions`, `useInfiniteActions`, `useAction`, `useActionCounts`, `useServerInfo`, `useServerStatus`, `useBackups`, `useAppInfo`. Writes: `useApiMutation("command_name", options)` (typed, invalidates related caches). Errors: `errorMessage(e)` from `@/lib/api`; codes on `e.code`.
- Direct calls: `invoke("command", args)` / `listen("event", cb)` from `@/lib/api`.
- Navigation: `navigate("keys", { new: "1" })`, `useRoute()` from `@/lib/router`.
- Formatting: `@/lib/format` (`formatRelative`, `formatDateTime`, `formatBytes`, `formatDuration`, `prettyJson`…); live clock `useNow(ms)` from `@/lib/hooks`.
- Shortcuts: `useHotkey("mod+s", fn, { allowInInputs })` from `@/lib/hooks` (ignored while typing or with a dialog open unless allowed).
- Tool look: `toolMeta(name)` / `familyTileClass` from `@/lib/tools` (families include `telegram`).
- Telegram: `useTelegramStatus`, `useTelegramApprovers`, `useTelegramChats`, `useTelegramMessages` from `@/lib/api/hooks`; status helpers in `@/lib/telegram`. Colour tokens `telegram`, `telegram-soft`, `telegram-fg` (`bg-telegram-soft text-telegram-fg`) are only for things that represent Telegram itself (chat avatars, message bubbles, the origin badge), never for states: those keep `success` / `warning` / `danger`.
- Clipboard / external links: `copyText`, `openExternal` from `@/lib/clipboard`.
- Shared controls: `useServerPause`, `useAutoApprove`, `useThemeControl` from `@/lib/controls`.
