//! Fixed texts of the bot, in the language of the app (Italian by default, English).
//! Dynamic parts are escaped by the callers; nothing here contains user data.

use flusso_core::models::Language;
use flusso_core::telegram::TgCommand;

pub(crate) struct Texts {
    pub code: &'static str,
    pub card_title: &'static str,
    pub list_title: &'static str,
    pub minimal_card: &'static str,
    pub minimal_item: &'static str,
    /// Neutral subject of a resolved message at the minimal level («Azione in FlussoMCP: Rifiutata»).
    pub minimal_subject: &'static str,
    pub key: &'static str,
    pub tags: &'static str,
    pub expires_at: &'static str,
    pub expires_on: &'static str,
    pub edit_hint: &'static str,
    pub btn_approve: &'static str,
    pub btn_reject: &'static str,
    pub btn_confirm: &'static str,
    pub btn_cancel: &'static str,
    pub btn_open: &'static str,
    pub irreversible: &'static str,
    /// Why a card has no Approve button although the level would allow it.
    pub open_app_note: &'static str,
    pub row_permanent: &'static str,
    pub row_recipients: &'static str,
    pub executing: &'static str,
    pub done: &'static str,
    pub rejected: &'static str,
    pub expired: &'static str,
    pub cancelled: &'static str,
    pub failed: &'static str,
    pub gone: &'static str,
    pub approved_by: &'static str,
    pub approved_app: &'static str,
    pub approved_auto: &'static str,
    pub rejected_by: &'static str,
    pub rejected_app: &'static str,
    pub ans_invalid: &'static str,
    pub ans_not_live: &'static str,
    pub ans_already_done: &'static str,
    pub ans_already_rejected: &'static str,
    pub ans_needs_confirm: &'static str,
    pub ans_confirm_expired: &'static str,
    pub ans_confirm_cancelled: &'static str,
    pub ans_held: &'static str,
    pub ans_taken: &'static str,
    pub ans_minimal: &'static str,
    pub to: &'static str,
    pub cc: &'static str,
    pub bcc: &'static str,
    pub reply_to: &'static str,
    pub subject: &'static str,
    pub file_create: &'static str,
    pub file_overwrite: &'static str,
    pub chat_renamed: &'static str,
    pub cmd_stale: &'static str,
    pub revoked: &'static str,
    pub attachments: &'static str,
    pub chat: &'static str,
    pub more_items: &'static str,
    pub welcome: &'static str,
    pub help: &'static str,
    pub new_approver: &'static str,
    pub none_pending: &'static str,
    pub status_title: &'static str,
    pub server_running: &'static str,
    pub server_paused: &'static str,
    pub server_stopped: &'static str,
    pub pending_count: &'static str,
    pub auto_on: &'static str,
    pub auto_off: &'static str,
    pub version: &'static str,
    pub update_available: &'static str,
    pub paused: &'static str,
    pub resumed: &'static str,
    pub update_notice: &'static str,
    pub test_message: &'static str,
    pub unlinked: &'static str,
    pub cmd_pending: &'static str,
    pub cmd_status: &'static str,
    pub cmd_pause: &'static str,
    pub cmd_resume: &'static str,
    pub cmd_help: &'static str,
}

const IT: Texts = Texts {
    code: "it",
    card_title: "Azione in attesa di approvazione",
    list_title: "Azioni in attesa di approvazione",
    minimal_card: "Un'azione è in attesa di approvazione in FlussoMCP.",
    minimal_item: "Azione in attesa",
    minimal_subject: "Azione in FlussoMCP",
    key: "Chiave",
    tags: "Tag",
    expires_at: "Scade alle",
    expires_on: "del",
    edit_hint: "Per modificarla prima di approvare apri FlussoMCP.",
    btn_approve: "Approva",
    btn_reject: "Rifiuta",
    btn_confirm: "Sì, approva",
    btn_cancel: "Indietro",
    btn_open: "Dettagli",
    irreversible: "Azione definitiva: dopo l'approvazione non potrai tornare indietro.",
    open_app_note: "Questa scheda non mostra tutti i destinatari: per approvare apri FlussoMCP.",
    row_permanent: "Definitiva: apri i dettagli per confermare.",
    row_recipients: "Più destinatari: apri i dettagli per approvare.",
    executing: "In esecuzione…",
    done: "Eseguita",
    rejected: "Rifiutata",
    expired: "Scaduta",
    cancelled: "Annullata",
    failed: "Fallita",
    gone: "Non più disponibile",
    approved_by: "approvata da",
    approved_app: "approvata dall'app",
    approved_auto: "auto-approvata",
    rejected_by: "da",
    rejected_app: "dall'app",
    ans_invalid: "Pulsante non più valido",
    ans_not_live: "FlussoMCP non era raggiungibile: tocca di nuovo",
    ans_already_done: "Già eseguita",
    ans_already_rejected: "Già rifiutata",
    ans_needs_confirm: "Serve una conferma",
    ans_confirm_expired: "Conferma scaduta: tocca di nuovo Approva",
    ans_confirm_cancelled: "Nessuna conferma: l'azione resta in attesa",
    ans_held: "Aggiornamento in corso: le approvazioni riprendono al riavvio",
    ans_taken: "Approvata: l'esito comparirà qui",
    ans_minimal: "Per approvare apri FlussoMCP",
    to: "A",
    cc: "Cc",
    bcc: "Ccn",
    reply_to: "Rispondi a",
    subject: "Oggetto",
    file_create: "nuovo file",
    file_overwrite: "sovrascrive",
    chat_renamed: "Attenzione: su Telegram questa chat ora si chiama",
    cmd_stale: "Questo comando è arrivato in ritardo (FlussoMCP non era raggiungibile) e non è stato eseguito. \
                Invialo di nuovo.",
    revoked: "Non sei più un approvatore di questo FlussoMCP: i pulsanti di questo messaggio non funzionano più.",
    attachments: "Allegati",
    chat: "Chat",
    more_items: "altri",
    welcome: "Collegato a FlussoMCP. Da ora le azioni in attesa di approvazione arrivano qui.",
    help: "Comandi:\n/pending - azioni in attesa\n/status - stato di FlussoMCP\n/pause - metti in pausa il server MCP\n\
           /resume - riprendi il server MCP\n/help - questo elenco",
    new_approver: "Nuovo approvatore collegato:",
    none_pending: "Nessuna azione in attesa.",
    status_title: "Stato di FlussoMCP",
    server_running: "Server MCP attivo",
    server_paused: "Server MCP in pausa",
    server_stopped: "Server MCP fermo",
    pending_count: "Azioni in attesa:",
    auto_on: "Auto-approvazione attiva",
    auto_off: "Auto-approvazione spenta",
    version: "Versione",
    update_available: "Aggiornamento disponibile:",
    paused: "Server MCP in pausa.",
    resumed: "Server MCP ripreso.",
    update_notice: "Apri l'app per installarla.",
    test_message: "Messaggio di prova da FlussoMCP: il collegamento funziona.",
    unlinked: "Questo bot non è più collegato a FlussoMCP: i pulsanti di questo messaggio non funzionano più.",
    cmd_pending: "Azioni in attesa",
    cmd_status: "Stato di FlussoMCP",
    cmd_pause: "Metti in pausa il server MCP",
    cmd_resume: "Riprendi il server MCP",
    cmd_help: "Elenco dei comandi",
};

const EN: Texts = Texts {
    code: "en",
    card_title: "Action waiting for approval",
    list_title: "Actions waiting for approval",
    minimal_card: "An action is waiting for approval in FlussoMCP.",
    minimal_item: "Action waiting",
    minimal_subject: "Action in FlussoMCP",
    key: "Key",
    tags: "Tags",
    expires_at: "Expires at",
    expires_on: "on",
    edit_hint: "To edit it before approving, open FlussoMCP.",
    btn_approve: "Approve",
    btn_reject: "Reject",
    btn_confirm: "Yes, approve",
    btn_cancel: "Back",
    btn_open: "Details",
    irreversible: "This is permanent: once approved it cannot be reversed.",
    open_app_note: "This card does not show every recipient: open FlussoMCP to approve.",
    row_permanent: "Permanent: open the details to confirm.",
    row_recipients: "Several recipients: open the details to approve.",
    executing: "Running…",
    done: "Done",
    rejected: "Rejected",
    expired: "Expired",
    cancelled: "Cancelled",
    failed: "Failed",
    gone: "No longer available",
    approved_by: "approved by",
    approved_app: "approved in the app",
    approved_auto: "auto-approved",
    rejected_by: "by",
    rejected_app: "in the app",
    ans_invalid: "This button is no longer valid",
    ans_not_live: "FlussoMCP was not reachable: tap again",
    ans_already_done: "Already done",
    ans_already_rejected: "Already rejected",
    ans_needs_confirm: "Confirmation needed",
    ans_confirm_expired: "Confirmation expired: tap Approve again",
    ans_confirm_cancelled: "Not confirmed: the action is still waiting",
    ans_held: "Update in progress: approvals resume after the restart",
    ans_taken: "Approved: the result will appear here",
    ans_minimal: "Open FlussoMCP to approve",
    to: "To",
    cc: "Cc",
    bcc: "Bcc",
    reply_to: "Reply to",
    subject: "Subject",
    file_create: "new file",
    file_overwrite: "overwrites",
    chat_renamed: "Warning: on Telegram this chat is now called",
    cmd_stale: "This command arrived late (FlussoMCP was not reachable) and was not run. Send it again.",
    revoked: "You are no longer an approver of this FlussoMCP: the buttons of this message no longer work.",
    attachments: "Attachments",
    chat: "Chat",
    more_items: "more",
    welcome: "Linked to FlussoMCP. From now on the actions waiting for approval arrive here.",
    help: "Commands:\n/pending - actions waiting\n/status - FlussoMCP status\n/pause - pause the MCP server\n\
           /resume - resume the MCP server\n/help - this list",
    new_approver: "New approver linked:",
    none_pending: "No action is waiting.",
    status_title: "FlussoMCP status",
    server_running: "MCP server running",
    server_paused: "MCP server paused",
    server_stopped: "MCP server stopped",
    pending_count: "Actions waiting:",
    auto_on: "Auto-approve on",
    auto_off: "Auto-approve off",
    version: "Version",
    update_available: "Update available:",
    paused: "MCP server paused.",
    resumed: "MCP server resumed.",
    update_notice: "Open the app to install it.",
    test_message: "Test message from FlussoMCP: the link works.",
    unlinked: "This bot is no longer linked to FlussoMCP: the buttons of this message no longer work.",
    cmd_pending: "Actions waiting",
    cmd_status: "FlussoMCP status",
    cmd_pause: "Pause the MCP server",
    cmd_resume: "Resume the MCP server",
    cmd_help: "List of commands",
};

pub(crate) fn texts(language: Language) -> &'static Texts {
    match language {
        Language::It => &IT,
        Language::En => &EN,
    }
}

/// The texts a stored message was written with (`it` for anything unknown).
pub(crate) fn texts_for_code(code: &str) -> &'static Texts {
    if code == EN.code { &EN } else { &IT }
}

impl Texts {
    /// «È disponibile FlussoMCP X. Apri l'app per installarla.» (`version` already escaped).
    pub fn update_message(&self, version: &str) -> String {
        if self.code == EN.code {
            format!("FlussoMCP {version} is available. {}", self.update_notice)
        } else {
            format!("È disponibile FlussoMCP {version}. {}", self.update_notice)
        }
    }

    /// What follows an excerpt that was cut («Testo tagliato (1.234 caratteri in tutto)…»).
    pub fn cut_note(&self, total: usize) -> String {
        if self.code == EN.code {
            format!("Text cut ({total} characters in all): the rest is in FlussoMCP.")
        } else {
            format!("Testo tagliato ({total} caratteri in tutto): il resto si legge in FlussoMCP.")
        }
    }

    /// Last line of a list when more actions are waiting than the ones it shows.
    pub fn list_more(&self, others: usize) -> String {
        match (self.code == EN.code, others) {
            (true, 1) => {
                "1 more action is waiting outside this list: see the other messages, /pending or FlussoMCP.".to_owned()
            }
            (true, n) => {
                format!(
                    "{n} more actions are waiting outside this list: see the other messages, /pending or FlussoMCP."
                )
            }
            (false, 1) => "Un'altra azione in attesa non è in questo elenco: la trovi negli altri messaggi, con \
                           /pending o in FlussoMCP."
                .to_owned(),
            (false, n) => format!(
                "Altre {n} azioni in attesa non sono in questo elenco: le trovi negli altri messaggi, con /pending \
                 o in FlussoMCP."
            ),
        }
    }

    /// Outcome of «Invia prova» (`bot` and `names` are plain text, not HTML).
    pub fn test_outcome(&self, bot: &str, delivered: usize, failed: &[String]) -> String {
        let english = self.code == EN.code;
        if !failed.is_empty() {
            let names = failed.join(", ");
            return if english {
                format!(
                    "The bot @{bot} answers, but the test message did not reach {names}. They must open the chat \
                     with the bot in Telegram and press Start (or unblock it)."
                )
            } else {
                format!(
                    "Il bot @{bot} risponde, ma il messaggio di prova non è arrivato a {names}. Deve aprire la chat \
                     con il bot su Telegram e premere Avvia (o sbloccarlo)."
                )
            };
        }
        match (english, delivered) {
            (true, 0) => format!("The bot @{bot} answers. No approver to write to yet."),
            (true, _) => format!("The bot @{bot} answers and the test message was delivered."),
            (false, 0) => format!("Il bot @{bot} risponde. Nessun approvatore a cui scrivere."),
            (false, _) => format!("Il bot @{bot} risponde e il messaggio di prova è stato consegnato."),
        }
    }

    pub fn commands(&self) -> Vec<TgCommand> {
        [
            ("pending", self.cmd_pending),
            ("status", self.cmd_status),
            ("pause", self.cmd_pause),
            ("resume", self.cmd_resume),
            ("help", self.cmd_help),
        ]
        .into_iter()
        .map(|(c, d)| TgCommand { command: c.to_owned(), description: d.to_owned() })
        .collect()
    }
}
