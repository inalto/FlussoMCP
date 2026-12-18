//! Approval messages: what is sent to the approvers and how it is kept in step with the queue
//! (DESIGN.md section 11.6). There is no approval logic here: the service only reconciles the
//! messages with the state of the actions, whoever changed it.

use std::collections::HashMap;

use chrono::Local;
use flusso_core::models::{
    Action, ActionFilter, ActionPreview, ActionStatus, DecidedBy, EmailPreview, FilePreviewOp, ResourceKind,
    TelegramApprover, TelegramChat, TelegramConnection, TelegramDetail,
};
use flusso_core::store::{NoticeItem, NoticeItemState, NoticeKind};
use flusso_core::telegram::{TgButton, TgEdit, TgError, TgKeyboard, TgResult, html_escape};
use flusso_core::{Result, now};

use crate::link::new_nonce;
use crate::service::TelegramService;
use crate::texts::{Texts, texts, texts_for_code};

/// Telegram accepts 4096 characters: the cards stay well below.
const MAX_MESSAGE_CHARS: usize = 3500;
const LIST_SIZE: usize = 10;
const MAX_TAGS: usize = 6;
/// Recipients a card lists in full. Beyond this the card cannot show who gets the email, and
/// then it does not offer Approve.
const MAX_SHOWN_RECIPIENTS: usize = 20;
const MAX_ADDRESS_CHARS: usize = 120;

/// How much room the dynamic parts get; shrunk until the message fits. Zero drops the part.
#[derive(Clone, Copy)]
struct Budget {
    summary: usize,
    excerpt: usize,
    /// Text of the error of a failed action.
    error: usize,
}

const BUDGETS: [Budget; 4] = [
    Budget { summary: 500, excerpt: 600, error: 300 },
    Budget { summary: 200, excerpt: 0, error: 80 },
    Budget { summary: 80, excerpt: 0, error: 0 },
    Budget { summary: 0, excerpt: 0, error: 0 },
];

/// Names needed to describe an action: tool labels and tags.
pub(crate) struct Names {
    /// Tool name -> (English title, tag ids).
    tools: HashMap<String, (String, Vec<String>)>,
    tags: HashMap<String, String>,
}

/// What a row of a message shows for its action.
enum View {
    Open,
    Confirming,
    Executing,
    /// The outcome, already HTML.
    Final(String),
}

type Rendered = (String, Option<TgKeyboard>);

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    s.chars().take(max.saturating_sub(1)).collect::<String>() + "…"
}

fn esc(s: &str, max: usize) -> String {
    html_escape(&cut(s, max))
}

/// Italian labels of the tools (the catalog only has the English titles given to the AI).
fn tool_label_it(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "mail_send" => "Invia email",
        "mail_reply" => "Rispondi a un'email",
        "mail_save_draft" => "Salva bozza",
        "mail_move" => "Sposta email",
        "mail_set_flags" => "Cambia flag",
        "mail_delete" => "Cestina email",
        "files_write" => "Scrivi file",
        "files_mkdir" => "Crea cartella",
        "files_move" => "Sposta file",
        "files_delete" => "Elimina file",
        "telegram_send_message" => "Invia messaggio Telegram",
        _ => return None,
    })
}

fn view(t: &Texts, item: &NoticeItem, action: Option<&Action>, error_max: usize) -> View {
    let Some(a) = action else { return View::Final(format!("<b>{}</b>", html_escape(t.gone))) };
    match a.status {
        ActionStatus::Pending => match item.state {
            NoticeItemState::Open => View::Open,
            NoticeItemState::Confirming => View::Confirming,
            NoticeItemState::Closed => View::Final(format!("<b>{}</b>", html_escape(t.gone))),
        },
        ActionStatus::Approved | ActionStatus::Executing => View::Executing,
        _ => View::Final(outcome(t, a, error_max)),
    }
}

/// «<b>Eseguita</b> · approvata da Mario (Telegram)» and the like. `error_max` = 0 leaves the
/// text of the error out.
fn outcome(t: &Texts, a: &Action, error_max: usize) -> String {
    let who = a.decided_by_name.as_deref().unwrap_or("Telegram");
    let approved = match &a.decided_by {
        Some(DecidedBy::Telegram(_)) => format!(" · {} {} (Telegram)", html_escape(t.approved_by), esc(who, 64)),
        Some(DecidedBy::User) => format!(" · {}", html_escape(t.approved_app)),
        Some(DecidedBy::Auto | DecidedBy::Rule(_) | DecidedBy::Key) => format!(" · {}", html_escape(t.approved_auto)),
        Some(DecidedBy::System) | None => String::new(),
    };
    match a.status {
        ActionStatus::Done => format!("<b>{}</b>{approved}", html_escape(t.done)),
        ActionStatus::Failed => {
            let error = a.error.as_deref().filter(|_| error_max > 0).map(|e| format!(": {}", esc(e, error_max)));
            format!("<b>{}</b>{approved}{}", html_escape(t.failed), error.unwrap_or_default())
        }
        ActionStatus::Rejected => {
            let by = match &a.decided_by {
                Some(DecidedBy::Telegram(_)) => format!(" {} {} (Telegram)", html_escape(t.rejected_by), esc(who, 64)),
                Some(DecidedBy::User) => format!(" {}", html_escape(t.rejected_app)),
                _ => String::new(),
            };
            format!("<b>{}</b>{by}", html_escape(t.rejected))
        }
        ActionStatus::Expired => format!("<b>{}</b>", html_escape(t.expired)),
        ActionStatus::Cancelled => format!("<b>{}</b>", html_escape(t.cancelled)),
        ActionStatus::Pending | ActionStatus::Approved | ActionStatus::Executing => {
            format!("<i>{}</i>", html_escape(t.executing))
        }
    }
}

fn button(text: impl Into<String>, op: char, nonce: &str) -> TgButton {
    TgButton { text: text.into(), data: format!("{op}:{nonce}") }
}

fn is_permanent(a: &Action) -> bool {
    a.preview.as_ref().is_some_and(ActionPreview::is_destructive_permanent)
}

fn email_of(a: &Action) -> Option<&EmailPreview> {
    match a.preview.as_ref()? {
        ActionPreview::Email(e) => Some(e),
        _ => None,
    }
}

/// Who gets an email, one line per kind of recipient with its count: «A (3): …», «Cc (1): …»,
/// «Ccn (1): …» and, if set, where the replies go. Addresses only: a display name is whatever
/// the sender wants it to be. The flag says whether **every** address is there in full; when
/// it is not, the lines say how many are missing and the card does not offer Approve.
fn recipient_lines(t: &Texts, e: &EmailPreview) -> (Vec<String>, bool) {
    let mut complete = true;
    let mut left = MAX_SHOWN_RECIPIENTS;
    let mut lines = Vec::new();
    for (label, list) in [(t.to, &e.to), (t.cc, &e.cc), (t.bcc, &e.bcc), (t.reply_to, &e.reply_to)] {
        if list.is_empty() {
            continue;
        }
        let shown: Vec<String> = list
            .iter()
            .take(left)
            .map(|m| {
                complete &= m.email.chars().count() <= MAX_ADDRESS_CHARS;
                esc(&m.email, MAX_ADDRESS_CHARS)
            })
            .collect();
        left -= shown.len();
        let hidden = list.len() - shown.len();
        let mut line = format!("{} ({}): {}", html_escape(label), list.len(), shown.join(", "));
        if hidden > 0 {
            complete = false;
            let sep = if shown.is_empty() { "" } else { ", " };
            line.push_str(&format!("{sep}<b>+{hidden} {}</b>", html_escape(t.more_items)));
        }
        lines.push(line);
    }
    (lines, complete)
}

/// How many addresses an email goes to, copies included.
fn recipient_count(e: &EmailPreview) -> usize {
    e.to.len() + e.cc.len() + e.bcc.len()
}

/// Whether the card of this action names everybody the action writes to.
fn card_is_complete(t: &Texts, a: &Action) -> bool {
    email_of(a).is_none_or(|e| is_draft(e) || recipient_lines(t, e).1)
}

/// A draft is saved, not sent: nobody receives it.
fn is_draft(e: &EmailPreview) -> bool {
    e.mode == flusso_core::models::EmailPreviewMode::Draft
}

/// Whether a row of a list can show the recipients: one address fits, more need the card.
fn row_is_complete(t: &Texts, a: &Action) -> bool {
    email_of(a).is_none_or(|e| is_draft(e) || (recipient_count(e) <= 1 && recipient_lines(t, e).1))
}

/// Whether the message of this kind shows who receives the action, which is the condition for
/// its Approve button (the handler of the button checks the same thing).
pub(crate) fn shows_recipients(kind: NoticeKind, a: &Action) -> bool {
    // The answer does not depend on the language.
    let t = texts_for_code("it");
    match kind {
        NoticeKind::Single => card_is_complete(t, a),
        NoticeKind::List => row_is_complete(t, a),
    }
}

/// Who the action writes to, shown from the `summary` level up: the addresses of an email, the
/// identity of a Telegram chat. `chat` is the chat as it is now, when it still exists.
fn identity_lines(t: &Texts, a: &Action, chat: Option<&TelegramChat>) -> Vec<String> {
    match a.preview.as_ref() {
        Some(ActionPreview::Email(e)) => recipient_lines(t, e).0,
        Some(ActionPreview::Telegram(p)) => {
            // The title is a name somebody chose; the @username and the id tell two chats with
            // the same name apart.
            let mut line = format!("{}: {}", html_escape(t.chat), esc(&p.chat_title, 64));
            let username = chat.map_or(p.chat_username.as_deref(), |c| c.username.as_deref());
            if let Some(u) = username.filter(|u| !u.is_empty()) {
                line.push_str(&format!(" · @{}", esc(u, 40)));
            }
            let tg_id = chat.map_or(p.chat_tg_id, |c| c.tg_chat_id);
            if tg_id != 0 {
                line.push_str(&format!(" · id {tg_id}"));
            }
            let mut lines = vec![line];
            if let Some(live) = chat.and_then(|c| c.live_title.as_deref()) {
                lines.push(format!("<b>{} «{}».</b>", html_escape(t.chat_renamed), esc(live, 64)));
            }
            lines
        }
        _ => vec![],
    }
}

/// Text written by somebody (an email body, a chat message) as a quote, with a note when it
/// does not fit: the approver must know that there is more than what is shown.
fn quote(t: &Texts, text: &str, max: usize) -> String {
    let text = text.trim_end();
    let total = text.chars().count();
    let mut out = format!("<blockquote>{}</blockquote>", esc(text, max));
    if total > max {
        out.push_str(&format!("\n<i>{}</i>", html_escape(&t.cut_note(total))));
    }
    out
}

/// The excerpt of the content shown at the `preview` level (already HTML).
fn excerpt(t: &Texts, a: &Action, max: usize) -> Option<String> {
    if max == 0 {
        return None;
    }
    Some(match a.preview.as_ref()? {
        ActionPreview::Email(e) => {
            let mut out =
                format!("{}: {}\n{}", html_escape(t.subject), esc(&e.subject, 200), quote(t, &e.body_text, max));
            if !e.attachments.is_empty() {
                let names: Vec<&str> = e.attachments.iter().take(8).map(|x| x.filename.as_str()).collect();
                let more = e.attachments.len().saturating_sub(8);
                let more = if more > 0 { format!(", +{more} {}", html_escape(t.more_items)) } else { String::new() };
                out.push_str(&format!(
                    "\n{} ({}): {}{more}",
                    html_escape(t.attachments),
                    e.attachments.len(),
                    esc(&names.join(", "), 300)
                ));
            }
            out
        }
        ActionPreview::File(f) => {
            let mode = match f.operation {
                FilePreviewOp::Create => t.file_create,
                FilePreviewOp::Overwrite => t.file_overwrite,
            };
            let mut out =
                format!("<code>{}/{}</code> ({})", esc(&f.folder_label, 80), esc(&f.path, 200), html_escape(mode));
            if let Some(diff) = f.diff.as_deref().map(str::trim_end).filter(|d| !d.trim().is_empty()) {
                out.push_str(&format!("\n<pre>{}</pre>", esc(diff, max)));
                let total = diff.chars().count();
                if total > max {
                    out.push_str(&format!("\n<i>{}</i>", html_escape(&t.cut_note(total))));
                }
            }
            out
        }
        ActionPreview::Operation(op) => {
            let mut lines = vec![format!("<b>{}</b>", esc(&op.title, 120))];
            lines.extend(op.fields.iter().take(8).map(|f| format!("{}: {}", esc(&f.label, 40), esc(&f.value, 160))));
            lines.extend(op.items.iter().take(10).map(|i| format!("• {}", esc(i, 120))));
            if op.items.len() > 10 {
                lines.push(format!("… {} {}", op.items.len() - 10, html_escape(t.more_items)));
            }
            lines.join("\n")
        }
        ActionPreview::Telegram(p) => quote(t, &p.text, max),
    })
}

impl Names {
    fn tool(&self, t: &Texts, tool: &str) -> String {
        let label = if t.code == "it" { tool_label_it(tool).map(str::to_owned) } else { None };
        label.or_else(|| self.tools.get(tool).map(|(title, _)| title.clone())).unwrap_or_else(|| tool.to_owned())
    }

    fn tag_line(&self, t: &Texts, a: &Action, resource_tags: &[String]) -> Option<String> {
        let tool_tags = self.tools.get(&a.tool).map(|(_, ids)| ids.as_slice()).unwrap_or_default();
        let mut names: Vec<&str> = Vec::new();
        for id in tool_tags.iter().chain(resource_tags) {
            if let Some(name) = self.tags.get(id)
                && !names.contains(&name.as_str())
            {
                names.push(name);
            }
        }
        names.truncate(MAX_TAGS);
        (!names.is_empty()).then(|| format!("{}: {}", html_escape(t.tags), esc(&names.join(", "), 200)))
    }
}

fn expiry_line(t: &Texts, a: &Action) -> Option<String> {
    let local = a.expires_at?.with_timezone(&Local);
    Some(format!(
        "{} {} {} {}",
        html_escape(t.expires_at),
        local.format("%H:%M"),
        html_escape(t.expires_on),
        local.format("%d/%m")
    ))
}

struct Entry<'a> {
    item: &'a NoticeItem,
    action: Option<&'a Action>,
    resource_tags: Vec<String>,
    /// The chat of a `telegram_send_message`, as it is now.
    chat: Option<TelegramChat>,
}

fn render_single(t: &Texts, detail: TelegramDetail, e: &Entry<'_>, names: &Names, b: Budget) -> Rendered {
    let minimal = detail == TelegramDetail::Minimal;
    let v = view(t, e.item, e.action, if minimal { 0 } else { b.error });
    let nonce = e.item.nonce.as_str();
    // Approve only for what the card shows: not at the minimal level, and not for an email
    // whose recipients do not all fit.
    let complete = e.action.is_none_or(|a| card_is_complete(t, a));
    let keyboard = match (&v, minimal || !complete) {
        (View::Open | View::Confirming, true) => Some(vec![vec![button(t.btn_reject, 'r', nonce)]]),
        (View::Open, false) => Some(vec![vec![button(t.btn_approve, 'a', nonce), button(t.btn_reject, 'r', nonce)]]),
        (View::Confirming, false) => {
            Some(vec![vec![button(t.btn_confirm, 'c', nonce), button(t.btn_cancel, 'x', nonce)]])
        }
        _ => None,
    };
    let head = match &v {
        View::Open | View::Confirming => format!("<b>{}</b>", html_escape(t.card_title)),
        View::Executing => format!("<i>{}</i>", html_escape(t.executing)),
        View::Final(text) => text.clone(),
    };
    let (Some(a), false) = (e.action, minimal) else {
        let text = match v {
            View::Open | View::Confirming => html_escape(t.minimal_card),
            // Once decided the message must not keep saying that something is waiting.
            _ => format!("{}: {head}", html_escape(t.minimal_subject)),
        };
        return (text, keyboard);
    };
    let mut lines = vec![head, format!("{} · <code>{}</code>", esc(&names.tool(t, &a.tool), 80), esc(&a.tool, 64))];
    if let Some(key) = a.api_key_name.as_deref() {
        lines.push(format!("{}: {}", html_escape(t.key), esc(key, 64)));
    }
    if b.summary > 0 {
        lines.push(esc(&a.summary, b.summary));
    }
    if matches!(v, View::Open | View::Confirming) {
        lines.extend(identity_lines(t, a, e.chat.as_ref()));
    }
    lines.extend(names.tag_line(t, a, &e.resource_tags));
    if matches!(v, View::Open | View::Confirming) {
        lines.extend(expiry_line(t, a));
        if detail == TelegramDetail::Preview {
            lines.extend(excerpt(t, a, b.excerpt));
        }
        if matches!(v, View::Confirming) {
            lines.push(format!("<b>{}</b>", html_escape(t.irreversible)));
        } else if complete {
            lines.push(html_escape(t.edit_hint));
        } else {
            lines.push(format!("<b>{}</b>", html_escape(t.open_app_note)));
        }
    }
    (lines.join("\n"), keyboard)
}

/// `others` = actions waiting that this list does not show.
fn render_list(
    t: &Texts,
    detail: TelegramDetail,
    entries: &[Entry<'_>],
    names: &Names,
    b: Budget,
    others: usize,
) -> Rendered {
    let minimal = detail == TelegramDetail::Minimal;
    let mut lines = vec![format!("<b>{}</b>", html_escape(t.list_title))];
    let mut keyboard: TgKeyboard = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let n = i + 1;
        let nonce = e.item.nonce.as_str();
        let v = view(t, e.item, e.action, if minimal { 0 } else { b.error });
        let open = matches!(v, View::Open | View::Confirming);
        lines.push(String::new());
        match (e.action, minimal) {
            (Some(a), false) => {
                let key = a.api_key_name.as_deref().map(|k| format!(" · {}", esc(k, 40))).unwrap_or_default();
                lines.push(format!("<b>{n}.</b> {}{key}", esc(&names.tool(t, &a.tool), 60)));
                if b.summary > 0 {
                    lines.push(esc(&a.summary, b.summary.min(200)));
                }
                if open && row_is_complete(t, a) {
                    lines.extend(identity_lines(t, a, e.chat.as_ref()));
                }
            }
            _ => lines.push(format!("<b>{n}.</b> {}", html_escape(t.minimal_item))),
        }
        let details = |why: &str, lines: &mut Vec<String>, keyboard: &mut TgKeyboard| {
            lines.push(format!("<i>{}</i>", html_escape(why)));
            keyboard.push(vec![button(format!("{n} · {}", t.btn_open), 'o', nonce)]);
        };
        match v {
            View::Open | View::Confirming if minimal => {
                keyboard.push(vec![button(format!("{} {n}", t.btn_reject), 'r', nonce)]);
            }
            // Not from a list: an irreversible action is confirmed on its own card, and an email
            // to several people is approved where all of them are listed.
            View::Open if e.action.is_some_and(is_permanent) => details(t.row_permanent, &mut lines, &mut keyboard),
            View::Open if e.action.is_some_and(|a| !row_is_complete(t, a)) => {
                details(t.row_recipients, &mut lines, &mut keyboard);
            }
            View::Open => keyboard.push(vec![
                button(format!("{} {n}", t.btn_approve), 'a', nonce),
                button(format!("{} {n}", t.btn_reject), 'r', nonce),
            ]),
            View::Confirming => {
                lines.push(format!("<b>{}</b>", html_escape(t.irreversible)));
                keyboard.push(vec![
                    button(format!("{} {n}", t.btn_confirm), 'c', nonce),
                    button(format!("{} {n}", t.btn_cancel), 'x', nonce),
                ]);
            }
            View::Executing => lines.push(format!("<i>{}</i>", html_escape(t.executing))),
            View::Final(text) => lines.push(text),
        }
    }
    if others > 0 && !keyboard.is_empty() {
        lines.push(String::new());
        lines.push(format!("<i>{}</i>", html_escape(&t.list_more(others))));
    }
    (lines.join("\n"), (!keyboard.is_empty()).then_some(keyboard))
}

fn fits(out: &Rendered) -> bool {
    out.0.chars().count() <= MAX_MESSAGE_CHARS
}

/// Renders with the largest budget that fits the message. When nothing that describes the
/// actions fits, the message falls back to what the `minimal` level shows, which never
/// carries an Approve or a confirmation button: a text that no longer says what the rows are
/// must not keep the buttons that approve them. `bare` is the last resort (no buttons).
fn fit(detail: TelegramDetail, bare: &str, render: impl Fn(TelegramDetail, Budget) -> Rendered) -> Rendered {
    for b in BUDGETS {
        let out = render(detail, b);
        if fits(&out) {
            return out;
        }
    }
    let out = render(TelegramDetail::Minimal, BUDGETS[BUDGETS.len() - 1]);
    if fits(&out) { out } else { (html_escape(bare), None) }
}

impl TelegramService {
    fn names(&self) -> Names {
        let tools = self.inner.engine.tools().unwrap_or_default();
        Names {
            tools: tools.into_iter().map(|t| (t.name, (t.title, t.tag_ids))).collect(),
            tags: self.inner.store.list_tags().unwrap_or_default().into_iter().map(|t| (t.id, t.name)).collect(),
        }
    }

    /// Tags of the resource of an action and, for a Telegram message, the chat as it is now.
    fn resource(&self, a: &Action) -> (Vec<String>, Option<TelegramChat>) {
        let store = &self.inner.store;
        let Some(id) = a.resource_id.as_deref() else { return (vec![], None) };
        match a.resource_kind {
            Some(ResourceKind::MailAccount) => {
                (store.get_mail_account(id).map(|x| x.tag_ids).unwrap_or_default(), None)
            }
            Some(ResourceKind::Folder) => (store.get_folder(id).map(|x| x.tag_ids).unwrap_or_default(), None),
            Some(ResourceKind::TelegramChat) => {
                let chat = store.get_telegram_chat(id).ok();
                (chat.as_ref().map(|c| c.tag_ids.clone()).unwrap_or_default(), chat)
            }
            None => (vec![], None),
        }
    }

    fn render(
        &self,
        t: &Texts,
        kind: NoticeKind,
        detail: TelegramDetail,
        items: &[NoticeItem],
        actions: &[Option<Action>],
    ) -> (String, Option<TgKeyboard>) {
        let names = self.names();
        let entries: Vec<Entry<'_>> = items
            .iter()
            .zip(actions)
            .map(|(item, action)| {
                let (resource_tags, chat) = action.as_ref().map(|a| self.resource(a)).unwrap_or_default();
                Entry { item, action: action.as_ref(), resource_tags, chat }
            })
            .collect();
        match (kind, entries.first()) {
            (NoticeKind::Single, Some(first)) => {
                fit(detail, t.minimal_subject, |d, b| render_single(t, d, first, &names, b))
            }
            _ => {
                // What is waiting and is not in this list, so that ten rows never pass for all.
                let here = actions.iter().flatten().filter(|a| a.status == ActionStatus::Pending).count();
                let waiting = self.inner.store.action_counts().map(|c| c.pending).unwrap_or(0);
                let others = usize::try_from(waiting).unwrap_or(usize::MAX).saturating_sub(here);
                fit(detail, t.list_title, |d, b| render_list(t, d, &entries, &names, b, others))
            }
        }
    }

    /// Rewrites one approval message from the current state of its actions.
    pub(crate) async fn refresh_notice(&self, token: &str, notice_id: &str) -> TgResult<()> {
        let store = &self.inner.store;
        let notice = store.get_telegram_notice(notice_id).map_err(|e| TgError::Protocol(e.to_string()))?;
        let actions: Vec<Option<Action>> = notice.items.iter().map(|i| store.get_action(&i.action_id).ok()).collect();
        // A message keeps the language and the detail level it was written with.
        let t = texts_for_code(&notice.language);
        let (text, keyboard) = self.render(t, notice.kind, notice.detail, &notice.items, &actions);
        let edit = TgEdit { chat_id: notice.tg_chat_id, message_id: notice.tg_message_id, text, html: true, keyboard };
        self.inner.api.edit_message(token, &edit).await
    }

    async fn send_notice(
        &self,
        token: &str,
        approver: &TelegramApprover,
        kind: NoticeKind,
        actions: &[&Action],
    ) -> TgResult<()> {
        let settings = self.settings();
        let t = texts(settings.ui.language);
        let detail = settings.telegram.detail;
        let items: Vec<NoticeItem> = actions
            .iter()
            .enumerate()
            .map(|(i, a)| NoticeItem {
                action_id: a.id.clone(),
                position: u32::try_from(i).unwrap_or(u32::MAX),
                nonce: new_nonce(),
                state: NoticeItemState::Open,
                confirm_until: None,
            })
            .collect();
        let owned: Vec<Option<Action>> = actions.iter().map(|a| Some((*a).clone())).collect();
        let (text, keyboard) = self.render(t, kind, detail, &items, &owned);
        let sent = self.send_html(token, approver.tg_chat_id, text, keyboard).await?;
        let pairs: Vec<(String, String)> = items.into_iter().map(|i| (i.action_id, i.nonce)).collect();
        if let Err(e) =
            self.inner.store.insert_telegram_notice(&approver.id, sent.message_id, kind, detail, t.code, &pairs)
        {
            // Without the record the buttons of that message answer "no longer valid".
            tracing::warn!(error = %e, "cannot record an approval message");
        }
        Ok(())
    }

    /// The card of one action (also what `[n · Apri]` sends).
    pub(crate) async fn send_single(&self, token: &str, approver: &TelegramApprover, action: &Action) -> TgResult<()> {
        self.send_notice(token, approver, NoticeKind::Single, &[action]).await
    }

    fn pending_actions(&self) -> Result<Vec<Action>> {
        Ok(self
            .inner
            .store
            .list_actions(&ActionFilter {
                statuses: vec![ActionStatus::Pending],
                oldest_first: true,
                limit: Some(500),
                ..Default::default()
            })?
            .items)
    }

    /// `/pending`: a list message with the first ten actions waiting (the list itself says how
    /// many more there are). Asked for by the approver: it does not count against `card_window`.
    pub(crate) async fn send_pending_list(&self, token: &str, approver: &TelegramApprover) -> Result<()> {
        let pending = self.pending_actions()?;
        let first: Vec<&Action> = pending.iter().take(LIST_SIZE).collect();
        let sent = if first.is_empty() {
            self.send_html(token, approver.tg_chat_id, html_escape(self.texts().none_pending), None).await.map(|_| ())
        } else {
            self.send_notice(token, approver, NoticeKind::List, &first).await
        };
        if let Err(e) = sent {
            tracing::debug!(error = %e, "cannot answer /pending");
        }
        Ok(())
    }

    /// Brings the approval messages in line with the queue: new pending actions are sent to
    /// every approver, messages of actions decided anywhere lose their buttons and show the
    /// outcome. Safe to call at any time; one pass runs at a time.
    pub async fn reconcile(&self) {
        let _one_at_a_time = self.inner.reconcile_lock.lock().await;
        if let Err(e) = self.reconcile_pass().await {
            tracing::warn!(error = %e, "cannot reconcile the Telegram approval messages");
        }
    }

    async fn reconcile_pass(&self) -> Result<()> {
        let store = &self.inner.store;
        let Some(token) = self.token() else { return Ok(()) };
        if !self.settings().telegram.enabled {
            return Ok(());
        }
        let unauthorized = || {
            matches!(self.inner.state.lock().map(|s| s.connection.clone()), Ok(Some(TelegramConnection::Unauthorized)))
        };
        if unauthorized() {
            return Ok(());
        }
        // 1. Messages whose actions moved on.
        for notice in store.open_telegram_notices()? {
            let mut dirty = notice.dirty;
            let mut waiting = false;
            for item in notice.items.iter().filter(|i| i.state != NoticeItemState::Closed) {
                match store.get_action(&item.action_id).ok().map(|a| a.status) {
                    Some(ActionStatus::Pending) => {
                        waiting = true;
                        let expired = item.state == NoticeItemState::Confirming
                            && item.confirm_until.is_none_or(|until| now() > until);
                        if expired {
                            let nonce = new_nonce();
                            store.set_telegram_notice_item(
                                &notice.id,
                                &item.action_id,
                                NoticeItemState::Open,
                                Some(&nonce),
                                None,
                            )?;
                            dirty = true;
                        }
                    }
                    Some(ActionStatus::Approved | ActionStatus::Executing) => {}
                    _ => {
                        store.set_telegram_notice_item(
                            &notice.id,
                            &item.action_id,
                            NoticeItemState::Closed,
                            None,
                            None,
                        )?;
                        dirty = true;
                    }
                }
            }
            if !dirty {
                continue;
            }
            let all_closed = || {
                store
                    .get_telegram_notice(&notice.id)
                    .map(|n| n.items.iter().all(|i| i.state == NoticeItemState::Closed))
                    .unwrap_or(true)
            };
            // A message we can no longer keep in step. If some of its actions still wait, its
            // record goes: they count as never shown and are sent again as soon as that works
            // (the approver unblocked the bot, the network is back). Otherwise it is closed.
            let give_up = || {
                if waiting { store.forget_telegram_notice(&notice.id) } else { store.close_telegram_notice(&notice.id) }
            };
            match self.refresh_notice(&token, &notice.id).await {
                // BadRequest: the message was deleted or already says the same.
                Ok(()) | Err(TgError::BadRequest(_)) => {
                    store.set_telegram_notice_dirty(&notice.id, false)?;
                    if all_closed() {
                        store.close_telegram_notice(&notice.id)?;
                    }
                }
                // The approver blocked the bot: nothing more can be shown there.
                Err(TgError::Forbidden(_)) => give_up()?,
                Err(TgError::Unauthorized) => return Ok(()),
                Err(e) => {
                    // Retried at every pass, for 48 hours from the first failure: the age of the
                    // message does not matter (an action may wait for days before it is decided).
                    let since = store.telegram_notice_edit_failed(&notice.id)?;
                    if (now() - since).to_std().unwrap_or_default() > self.inner.cfg.edit_retry_max {
                        give_up()?;
                    }
                    tracing::debug!(error = %e, "cannot rewrite an approval message: retried at the next pass");
                }
            }
        }
        // 2. Actions the approvers have not been told about.
        let pending = self.pending_actions()?;
        if pending.is_empty() {
            return Ok(());
        }
        for approver in store.list_telegram_approvers()? {
            let told = store.telegram_noticed_actions(&approver.id)?;
            let fresh: Vec<&Action> = pending.iter().filter(|a| !told.contains(&a.id)).collect();
            if fresh.is_empty() {
                continue;
            }
            // At most `cards_per_window` messages per approver in `card_window`, across passes:
            // an assistant that queues one action every few seconds must not become one
            // notification each. What does not fit waits and leaves together, as a list.
            let slots = self.card_slots(&approver.id);
            if slots == 0 {
                self.wake_when_a_slot_frees(&approver.id);
                continue;
            }
            let batches: Vec<(NoticeKind, &[&Action])> = if fresh.len() <= slots {
                fresh.chunks(1).map(|c| (NoticeKind::Single, c)).collect()
            } else {
                fresh.chunks(LIST_SIZE).take(slots).map(|c| (NoticeKind::List, c)).collect()
            };
            let mut sent = 0;
            for (kind, actions) in batches {
                match self.send_notice(&token, &approver, kind, actions).await {
                    Ok(()) => {
                        sent += actions.len();
                        self.card_sent(&approver.id);
                    }
                    Err(TgError::Unauthorized) => return Ok(()),
                    Err(e) => {
                        // Blocked bot or network trouble: this approver waits for the next pass.
                        tracing::debug!(error = %e, "cannot send an approval message");
                        break;
                    }
                }
            }
            if sent < fresh.len() {
                self.wake_when_a_slot_frees(&approver.id);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_counts_characters() {
        assert_eq!(cut("àèìòù", 5), "àèìòù");
        assert_eq!(cut("àèìòù", 3), "àè…");
        assert_eq!(esc("<b>&", 10), "&lt;b&gt;&amp;");
    }

    #[test]
    fn a_message_that_cannot_describe_its_rows_loses_the_buttons_that_approve_them() {
        let approve = || Some(vec![vec![button("Approva", 'a', "n")]]);
        let reject = || Some(vec![vec![button("Rifiuta", 'r', "n")]]);
        let long = "x".repeat(MAX_MESSAGE_CHARS + 1);
        // fits at a smaller budget: unchanged
        let out = fit(TelegramDetail::Summary, "bare", |_, b| {
            (if b.error > 0 { long.clone() } else { "short".to_owned() }, approve())
        });
        assert_eq!(out, ("short".to_owned(), approve()));
        // nothing fits: what the minimal level shows (no Approve), never the old text + keyboard
        let out = fit(TelegramDetail::Summary, "bare", |d, _| match d {
            TelegramDetail::Minimal => ("minimal".to_owned(), reject()),
            _ => (long.clone(), approve()),
        });
        assert_eq!(out, ("minimal".to_owned(), reject()));
        // not even that: the bare title, without buttons
        let out = fit(TelegramDetail::Summary, "<bare>", |_, _| (long.clone(), approve()));
        assert_eq!(out, ("&lt;bare&gt;".to_owned(), None));
    }

    #[test]
    fn recipients_are_listed_by_kind_with_counts_and_a_marker_for_the_hidden_ones() {
        use flusso_core::models::{EmailPreviewMode, MailAddress};
        let t = texts_for_code("it");
        let boxes = |prefix: &str, n: usize| -> Vec<MailAddress> {
            (0..n)
                .map(|i| MailAddress { name: Some("Mario Rossi".into()), email: format!("{prefix}{i}@x.it") })
                .collect()
        };
        let mut e = EmailPreview {
            account_id: "acc".into(),
            account_label: "Lavoro".into(),
            mode: EmailPreviewMode::New,
            from: MailAddress { name: None, email: "io@x.it".into() },
            to: boxes("a", 2),
            cc: boxes("c", 1),
            bcc: boxes("b", 1),
            reply_to: vec![],
            subject: "s".into(),
            body_text: "b".into(),
            body_html: None,
            attachments: vec![],
            original_subject: None,
        };
        let (lines, complete) = recipient_lines(t, &e);
        assert!(complete);
        // addresses only: a display name is whatever the sender wants it to be
        assert_eq!(lines, ["A (2): a0@x.it, a1@x.it", "Cc (1): c0@x.it", "Ccn (1): b0@x.it"]);
        e.bcc = boxes("b", 30);
        let (lines, complete) = recipient_lines(t, &e);
        assert!(!complete);
        assert!(lines[2].starts_with("Ccn (30): b0@x.it") && lines[2].ends_with("<b>+13 altri</b>"), "{}", lines[2]);
        // an address too long to be shown whole is not "shown"
        e.bcc = vec![MailAddress { name: None, email: format!("{}@x.it", "l".repeat(200)) }];
        assert!(!recipient_lines(t, &e).1);
    }
}
