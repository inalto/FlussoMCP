//! Handling of what the bot receives: messages, link codes, commands, button presses and
//! membership changes (DESIGN.md sections 11.5, 11.7, 11.8, 11.9).

use flusso_core::models::{
    Action, ActionStatus, ActivityKind, ActivityOrigin, Decider, NewActivity, TelegramApprover, TelegramChatAccess,
    TelegramChatKind, TelegramDetail, TelegramDirection, TelegramLinkFailure, TelegramMessageKind,
};
use flusso_core::store::{NewTelegramMessage, NoticeItem, NoticeItemState, TelegramNotice};
use flusso_core::telegram::{TgCallback, TgChatMember, TgMessage, TgUpdate, TgUpdateKind, clean_label, html_escape};
use flusso_core::{CoreError, Result, now};
use flusso_engine::APPROVALS_HELD;
use tokio::time::Instant;

use crate::link::{MAX_LINK_ATTEMPTS, MAX_SENDER_ATTEMPTS, code_matches, new_nonce, parse_callback};
use crate::service::TelegramService;
use crate::texts::Texts;

/// `/name[@bot] argument`.
struct Command<'a> {
    name: String,
    target: Option<&'a str>,
    arg: &'a str,
}

fn parse_command(text: &str) -> Option<Command<'_>> {
    let rest = text.strip_prefix('/')?;
    let (head, arg) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let (name, target) = match head.split_once('@') {
        Some((n, t)) => (n, Some(t)),
        None => (head, None),
    };
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    Some(Command { name: name.to_ascii_lowercase(), target, arg: arg.trim() })
}

fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl TelegramService {
    /// Handles one update. `live` is `false` for updates that waited at Telegram while the app
    /// was not polling: a button pressed then must not run anything now. Idempotent (updates
    /// are delivered at least once).
    pub async fn handle_update(&self, update: TgUpdate, live: bool) {
        let _one_at_a_time = self.inner.update_lock.lock().await;
        let outcome = match update.kind {
            TgUpdateKind::Message(m) => self.on_message(m, live).await,
            TgUpdateKind::ChannelPost(m) => self.on_message(m, live).await,
            TgUpdateKind::Callback(cb) => self.on_callback(cb, live).await,
            TgUpdateKind::MyChatMember(c) => self.on_membership(c),
            TgUpdateKind::Other => Ok(()),
        };
        if let Err(e) = outcome {
            // Never the content of the update: only what went wrong on our side.
            tracing::warn!(error = %e, update_id = update.update_id, "cannot handle a Telegram update");
        }
    }

    fn on_membership(&self, c: TgChatMember) -> Result<()> {
        let store = &self.inner.store;
        if store.find_telegram_chat(c.chat.id)?.is_none() && !c.present {
            return Ok(());
        }
        store.observe_telegram_chat(c.chat.id, c.chat.kind, &chat_title(&c.chat.title), c.chat.username.as_deref())?;
        store.set_telegram_chat_presence(c.chat.id, c.present)?;
        self.publish_status();
        Ok(())
    }

    async fn on_message(&self, m: TgMessage, live: bool) -> Result<()> {
        let store = &self.inner.store;
        if let Some(new_id) = m.migrate_to_chat_id {
            // The group became a supergroup: same chat for us, new Telegram id.
            store.migrate_telegram_chat(m.chat.id, new_id)?;
            self.publish_status();
            return Ok(());
        }
        let was_known = store.find_telegram_chat(m.chat.id)?.is_some();
        let chat = store.observe_telegram_chat(
            m.chat.id,
            m.chat.kind,
            &chat_title(&m.chat.title),
            m.chat.username.as_deref(),
        )?;
        if !chat.bot_present {
            store.set_telegram_chat_presence(m.chat.id, true)?;
        }
        if !was_known {
            self.publish_status();
        }
        let private = m.chat.kind == TelegramChatKind::Private;
        let approver = match m.from.as_ref() {
            Some(u) if private && u.id == m.chat.id && !u.is_bot => store.find_telegram_approver(u.id, m.chat.id)?,
            _ => None,
        };
        if let Some(a) = &approver {
            store.touch_telegram_approver(&a.id)?;
        }
        let text = m.text.as_deref().unwrap_or_default().trim();
        if let Some(cmd) = parse_command(text) {
            let bot = store.telegram_bot()?.map(|b| b.username).unwrap_or_default();
            if cmd.target.is_none_or(|t| t.eq_ignore_ascii_case(&bot)) {
                // A control message: handled here, never stored, never readable by the AI.
                if cmd.name == "start" && !cmd.arg.is_empty() {
                    return self.try_link(&m, cmd.arg).await;
                }
                let Some(a) = approver else { return Ok(()) };
                // A live batch was sent while we were listening: fresh whatever the two clocks
                // say (`m.date` is Telegram's, ours may be minutes off). Only for a batch that
                // waited at Telegram the date is all there is; a command judged too old gets
                // an answer, so that a wrong clock never looks like a bot that ignores its owner.
                let age = now() - m.date;
                let fresh = live
                    || age < chrono::Duration::zero()
                    || age.to_std().is_ok_and(|a| a <= self.inner.cfg.command_max_age);
                if fresh {
                    self.run_command(&a, &cmd.name).await?;
                } else if is_known_command(&cmd.name) && self.stale_reply_due(&a.id) {
                    self.reply(&a, html_escape(self.texts().cmd_stale)).await;
                }
                return Ok(());
            }
        }
        // Stored only if the user had already allowed the chat when the message arrived.
        if chat.access != TelegramChatAccess::Allowed || (text.is_empty() && !m.has_media) {
            return Ok(());
        }
        let bot_id = store.telegram_bot()?.map(|b| b.id);
        let from = m.from.as_ref();
        if from.is_some_and(|u| Some(u.id) == bot_id) {
            return Ok(());
        }
        let sender_name = match from {
            Some(u) => Some(clean_label(&u.name)).filter(|n| !n.is_empty()),
            None => Some(chat.title.clone()),
        };
        let stored = store.insert_telegram_message(&NewTelegramMessage {
            chat_id: chat.id.clone(),
            tg_message_id: m.message_id,
            direction: TelegramDirection::In,
            sender_tg_id: from.map(|u| u.id),
            sender_name,
            sender_username: from.and_then(|u| u.username.as_deref()).map(clean_label),
            sender_is_bot: from.is_some_and(|u| u.is_bot),
            kind: if m.has_media { TelegramMessageKind::Media } else { TelegramMessageKind::Text },
            text: text.to_owned(),
            date: m.date,
            reply_to_tg_message_id: m.reply_to_message_id,
            action_id: None,
        })?;
        if stored.is_some() {
            self.publish_status();
        }
        Ok(())
    }

    /// `/start CODE` (DESIGN 11.5). A wrong code gets no answer.
    async fn try_link(&self, m: &TgMessage, typed: &str) -> Result<()> {
        let Some(from) = m.from.as_ref() else { return Ok(()) };
        if m.chat.kind != TelegramChatKind::Private || from.id != m.chat.id || from.is_bot {
            return Ok(());
        }
        // No comparison between `m.date` (Telegram's clock) and the creation of the code (our
        // clock): a PC a few seconds ahead would silently drop the one `/start` the deep link
        // sends. A message older than the code cannot carry it anyway: the code is random,
        // lives only in memory and is used once.
        enum Outcome {
            Linked,
            Ignored,
            Wrong,
            Cancelled,
        }
        let outcome = {
            let mut st = lock(&self.inner.state);
            match st.link.as_mut() {
                None => Outcome::Ignored,
                Some(link) if now() > link.expires_at => {
                    st.link = None;
                    st.link_failure = Some(TelegramLinkFailure::Expired);
                    Outcome::Cancelled
                }
                Some(link) if code_matches(&link.code, typed) => {
                    st.link = None;
                    st.link_failure = None;
                    Outcome::Linked
                }
                // This account already had its tries: it cannot use up everybody's.
                Some(link) if link.wrong_by.get(&from.id).is_some_and(|n| *n >= MAX_SENDER_ATTEMPTS) => {
                    Outcome::Ignored
                }
                Some(link) => {
                    *link.wrong_by.entry(from.id).or_default() += 1;
                    link.attempts += 1;
                    if link.attempts >= MAX_LINK_ATTEMPTS {
                        st.link = None;
                        st.link_failure = Some(TelegramLinkFailure::TooManyAttempts);
                        Outcome::Cancelled
                    } else {
                        Outcome::Wrong
                    }
                }
            }
        };
        match outcome {
            Outcome::Linked => {}
            Outcome::Ignored => return Ok(()),
            // The bot stays silent; the page shows that a wrong code arrived.
            Outcome::Wrong => {
                self.publish_status();
                return Ok(());
            }
            Outcome::Cancelled => {
                if lock(&self.inner.state).link_failure == Some(TelegramLinkFailure::TooManyAttempts) {
                    self.log(NewActivity {
                        kind: ActivityKind::Auth,
                        ok: false,
                        origin: Some(ActivityOrigin::Telegram),
                        ..NewActivity::system("Telegram: troppi codici di collegamento sbagliati, codice annullato")
                    });
                }
                self.publish_status();
                return Ok(());
            }
        }
        let store = &self.inner.store;
        let mut name = clean_label(&from.name);
        if name.is_empty() {
            name = "Telegram".to_owned();
        }
        let username = from.username.as_deref().map(clean_label).filter(|u| !u.is_empty());
        let (approver, created) = match store.link_telegram_approver(from.id, m.chat.id, &name, username.as_deref()) {
            Ok(r) => r,
            Err(CoreError::Conflict(_)) => {
                self.publish_status();
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        self.link_linked(&approver);
        self.log(NewActivity {
            origin: Some(ActivityOrigin::Telegram),
            actor: Some(approver.name.clone()),
            ..NewActivity::system(format!("Approvatore Telegram collegato: {}", approver.name))
        });
        let Some(token) = self.token() else { return Ok(()) };
        let t = self.texts();
        let welcome = format!("{}\n\n{}", html_escape(t.welcome), html_escape(t.help));
        if let Err(e) = self.send_html(&token, approver.tg_chat_id, welcome, None).await {
            tracing::debug!(error = %e, "cannot send the welcome message");
        }
        if created {
            let notice = format!("{} {}", html_escape(t.new_approver), html_escape(&approver.name));
            for other in store.list_telegram_approvers()?.into_iter().filter(|a| a.id != approver.id) {
                if let Err(e) = self.send_html(&token, other.tg_chat_id, notice.clone(), None).await {
                    tracing::debug!(error = %e, "cannot tell an approver about the new one");
                }
            }
        }
        // What is already waiting reaches the new approver too.
        self.wake_reconcile();
        Ok(())
    }

    /// Bot commands: only for approvers, in their private chat. Anything unknown is ignored.
    async fn run_command(&self, approver: &TelegramApprover, name: &str) -> Result<()> {
        let Some(token) = self.token() else { return Ok(()) };
        let t = self.texts();
        let reply = match name {
            "help" | "start" => html_escape(t.help),
            "pending" => return self.send_pending_list(&token, approver).await,
            "status" => self.status_text(t)?,
            "pause" | "resume" => {
                let pause = name == "pause";
                self.inner.engine.set_paused_as(pause, Some(&Decider::telegram(approver)))?;
                html_escape(if pause { t.paused } else { t.resumed })
            }
            _ => return Ok(()),
        };
        if let Err(e) = self.send_html(&token, approver.tg_chat_id, reply, None).await {
            tracing::debug!(error = %e, "cannot answer a bot command");
        }
        Ok(())
    }

    async fn reply(&self, approver: &TelegramApprover, html: String) {
        let Some(token) = self.token() else { return };
        if let Err(e) = self.send_html(&token, approver.tg_chat_id, html, None).await {
            tracing::debug!(error = %e, "cannot answer a bot command");
        }
    }

    fn status_text(&self, t: &Texts) -> Result<String> {
        let status = self.inner.engine.status();
        let settings = self.inner.store.get_settings()?;
        let server = match (status.state, status.paused) {
            (flusso_core::models::ServerState::Running, false) => t.server_running,
            (flusso_core::models::ServerState::Running, true) => t.server_paused,
            _ => t.server_stopped,
        };
        let auto = if settings.approval.auto_all_until.is_active(now()) { t.auto_on } else { t.auto_off };
        let mut lines = vec![
            format!("<b>{}</b>", html_escape(t.status_title)),
            html_escape(server),
            format!("{} {}", html_escape(t.pending_count), self.inner.store.action_counts()?.pending),
            html_escape(auto),
            format!("{} {}", html_escape(t.version), html_escape(&self.inner.cfg.app_version)),
        ];
        if let Some(v) = lock(&self.inner.state).available_update.clone() {
            lines.push(format!("{} {}", html_escape(t.update_available), html_escape(&v)));
        }
        Ok(lines.join("\n"))
    }

    fn log_unauthorized(&self) {
        let due = {
            let mut st = lock(&self.inner.state);
            let now = Instant::now();
            let due = st.last_auth_log.is_none_or(|t| now.duration_since(t) >= self.inner.cfg.auth_log_interval);
            if due {
                st.last_auth_log = Some(now);
            }
            due
        };
        if due {
            // No names: whoever it was is nobody to us.
            self.log(NewActivity {
                kind: ActivityKind::Auth,
                ok: false,
                origin: Some(ActivityOrigin::Telegram),
                ..NewActivity::system("Telegram: tentativo da un utente non autorizzato")
            });
        }
    }

    async fn answer(&self, token: &str, query_id: &str, text: &str) {
        if let Err(e) = self.inner.api.answer_callback(token, query_id, text, false).await {
            tracing::debug!(error = %e, "cannot answer a callback query");
        }
    }

    /// A button press. The order of the checks is the one of DESIGN 11.7 and is binding.
    async fn on_callback(&self, cb: TgCallback, live: bool) -> Result<()> {
        let Some(token) = self.token() else { return Ok(()) };
        let store = &self.inner.store;
        let t = self.texts();
        // 1. Shape of the data, message present, private chat.
        let parsed = cb.data.as_deref().and_then(parse_callback);
        let (Some((op, nonce)), Some(msg)) = (parsed, cb.message.as_ref()) else {
            self.answer(&token, &cb.id, t.ans_invalid).await;
            return Ok(());
        };
        if msg.chat.kind != TelegramChatKind::Private {
            self.answer(&token, &cb.id, t.ans_invalid).await;
            return Ok(());
        }
        // 2. An approver, by user id and chat id together.
        let Some(approver) = store.find_telegram_approver(cb.from.id, msg.chat.id)? else {
            self.answer(&token, &cb.id, "").await;
            self.log_unauthorized();
            return Ok(());
        };
        // 3. The nonce belongs to this approver, this chat and this very message.
        let found = store.find_telegram_notice_by_nonce(nonce)?.filter(|(n, _)| {
            n.approver_id == approver.id && n.tg_chat_id == msg.chat.id && n.tg_message_id == msg.message_id
        });
        let Some((notice, item)) = found else {
            self.answer(&token, &cb.id, t.ans_invalid).await;
            return Ok(());
        };
        // 4. Pressed while we were listening.
        if !live {
            self.answer(&token, &cb.id, t.ans_not_live).await;
            return Ok(());
        }
        store.touch_telegram_approver(&approver.id)?;
        // 5. Still to decide.
        let action = store.get_action(&item.action_id).ok();
        let Some(action) =
            action.clone().filter(|a| a.status == ActionStatus::Pending && item.state != NoticeItemState::Closed)
        else {
            self.answer(&token, &cb.id, state_answer(t, action.as_ref())).await;
            store.set_telegram_notice_dirty(&notice.id, true)?;
            self.wake_reconcile();
            return Ok(());
        };
        // 6. The operation.
        let who = Decider::telegram(&approver);
        match (op, item.state) {
            ('r', _) => {
                let text = match self.inner.engine.reject_as(&action.id, &who, None).await {
                    Ok(_) => t.rejected,
                    Err(_) => state_answer(t, store.get_action(&action.id).ok().as_ref()),
                };
                self.answer(&token, &cb.id, text).await;
                self.decided(&notice)?;
            }
            ('a', NoticeItemState::Open) => {
                if notice.detail == TelegramDetail::Minimal || !crate::notify::shows_recipients(notice.kind, &action) {
                    // Nothing is approved without being seen: neither an action the message
                    // does not describe, nor an email whose recipients it does not list.
                    self.answer(&token, &cb.id, t.ans_minimal).await;
                } else if action.preview.as_ref().is_some_and(|p| p.is_destructive_permanent()) {
                    let until = now()
                        + chrono::Duration::from_std(self.inner.cfg.confirm_window)
                            .unwrap_or_else(|_| chrono::Duration::seconds(60));
                    store.set_telegram_notice_item(
                        &notice.id,
                        &action.id,
                        NoticeItemState::Confirming,
                        Some(&new_nonce()),
                        Some(until),
                    )?;
                    self.answer(&token, &cb.id, t.ans_needs_confirm).await;
                    self.show(&token, &notice).await;
                } else {
                    self.approve(&token, &cb, &notice, &action, who).await?;
                }
            }
            ('c', NoticeItemState::Confirming) => {
                if item.confirm_until.is_some_and(|until| now() <= until) {
                    self.approve(&token, &cb, &notice, &action, who).await?;
                } else {
                    self.reopen(&notice, &item)?;
                    self.answer(&token, &cb.id, t.ans_confirm_expired).await;
                    self.show(&token, &notice).await;
                }
            }
            ('x', NoticeItemState::Confirming) => {
                self.reopen(&notice, &item)?;
                self.answer(&token, &cb.id, t.ans_confirm_cancelled).await;
                self.show(&token, &notice).await;
            }
            ('o', NoticeItemState::Open) => {
                self.answer(&token, &cb.id, "").await;
                if let Err(e) = self.send_single(&token, &approver, &action).await {
                    tracing::debug!(error = %e, "cannot send the card of an action");
                }
            }
            _ => self.answer(&token, &cb.id, t.ans_invalid).await,
        }
        Ok(())
    }

    /// Back to `open`, with a new nonce: the confirmation buttons stop working.
    fn reopen(&self, notice: &TelegramNotice, item: &NoticeItem) -> Result<()> {
        self.inner.store.set_telegram_notice_item(
            &notice.id,
            &item.action_id,
            NoticeItemState::Open,
            Some(&new_nonce()),
            None,
        )
    }

    /// Rewrites the message right away (the keyboard changed) and clears its dirty mark.
    async fn show(&self, token: &str, notice: &TelegramNotice) {
        match self.refresh_notice(token, &notice.id).await {
            Ok(()) => {
                let _ = self.inner.store.set_telegram_notice_dirty(&notice.id, false);
            }
            Err(e) => {
                tracing::debug!(error = %e, "cannot rewrite an approval message");
                self.wake_reconcile();
            }
        }
    }

    fn decided(&self, notice: &TelegramNotice) -> Result<()> {
        self.inner.store.set_telegram_notice_dirty(&notice.id, true)?;
        self.wake_reconcile();
        Ok(())
    }

    /// Approves through the engine, in a task of its own so that polling never waits for a slow
    /// execution. The answer to the button says what is known after `approve_wait`.
    async fn approve(
        &self,
        token: &str,
        cb: &TgCallback,
        notice: &TelegramNotice,
        action: &Action,
        who: Decider,
    ) -> Result<()> {
        let t = self.texts();
        let engine = self.inner.engine.clone();
        let svc = self.clone();
        let id = action.id.clone();
        let mut task = tokio::spawn(async move {
            let outcome = engine.approve_as(&id, &who, None).await;
            svc.wake_reconcile();
            outcome
        });
        let current = || state_answer(t, self.inner.store.get_action(&action.id).ok().as_ref());
        let (text, running) = match tokio::time::timeout(self.inner.cfg.approve_wait, &mut task).await {
            Ok(Ok(Ok(done))) => (
                match done.status {
                    ActionStatus::Done => t.done,
                    ActionStatus::Failed => t.failed,
                    _ => state_answer(t, Some(&done)),
                },
                false,
            ),
            Ok(Ok(Err(CoreError::Conflict(m)))) if m == APPROVALS_HELD => (t.ans_held, false),
            Ok(Ok(Err(_))) => (current(), false),
            Ok(Err(_)) => (t.failed, false),
            Err(_) => (t.ans_taken, true),
        };
        self.answer(token, &cb.id, text).await;
        if running {
            // Shows «In esecuzione…» until the outcome arrives.
            self.show(token, notice).await;
        }
        self.decided(notice)
    }
}

fn is_known_command(name: &str) -> bool {
    matches!(name, "help" | "start" | "pending" | "status" | "pause" | "resume")
}

fn chat_title(raw: &str) -> String {
    let title = clean_label(raw);
    if title.is_empty() { "Chat".to_owned() } else { title }
}

/// What a button answers when its action is no longer waiting.
fn state_answer(t: &'static Texts, action: Option<&Action>) -> &'static str {
    match action.map(|a| a.status) {
        Some(ActionStatus::Done) => t.ans_already_done,
        Some(ActionStatus::Rejected) => t.ans_already_rejected,
        Some(ActionStatus::Expired) => t.expired,
        Some(ActionStatus::Cancelled) => t.cancelled,
        Some(ActionStatus::Failed) => t.failed,
        Some(ActionStatus::Approved | ActionStatus::Executing) => t.executing,
        Some(ActionStatus::Pending) | None => t.ans_invalid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_parsed() {
        let c = parse_command("/start ABCD-2345").unwrap();
        assert_eq!((c.name.as_str(), c.target, c.arg), ("start", None, "ABCD-2345"));
        let c = parse_command("/Pending@Flusso_Bot").unwrap();
        assert_eq!((c.name.as_str(), c.target, c.arg), ("pending", Some("Flusso_Bot"), ""));
        assert!(parse_command("ciao /start").is_none());
        assert!(parse_command("/").is_none());
        assert!(parse_command("/a-b").is_none());
    }
}
