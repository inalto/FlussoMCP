//! Minimal in-process IMAP and SMTP servers used by the end-to-end tests.
//!
//! They implement just enough of the protocols (plain TCP, no TLS) for `ImapSmtpBackend` to run
//! its operations against them. They are NOT a conformance test of real servers.

#![allow(dead_code)]

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

pub const PASSWORD: &str = "s3cret";

#[derive(Debug, Clone)]
pub struct Msg {
    pub uid: u32,
    pub flags: BTreeSet<String>,
    pub raw: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct FakeFolder {
    pub name: String,
    pub attrs: &'static str,
    pub next_uid: u32,
    pub msgs: Vec<Msg>,
}

#[derive(Debug, Default)]
pub struct ImapState {
    pub folders: Vec<FakeFolder>,
    /// Every command line received (passwords redacted), for assertions.
    pub log: Vec<String>,
}

impl ImapState {
    pub fn folder(&self, name: &str) -> &FakeFolder {
        self.folders.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no folder {name}"))
    }

    pub fn add(&mut self, folder: &str, flags: &[&str], raw: &str) -> u32 {
        let f = self.folders.iter_mut().find(|f| f.name == folder).expect("folder");
        let uid = f.next_uid;
        f.next_uid += 1;
        f.msgs.push(Msg { uid, flags: flags.iter().map(|s| s.to_string()).collect(), raw: raw.as_bytes().to_vec() });
        uid
    }
}

pub type SharedImap = Arc<Mutex<ImapState>>;

pub fn new_imap_state() -> SharedImap {
    let folder = |name: &str, attrs: &'static str| FakeFolder { name: name.into(), attrs, next_uid: 1, msgs: vec![] };
    Arc::new(Mutex::new(ImapState {
        folders: vec![
            folder("INBOX", ""),
            folder("Sent", "\\Sent"),
            folder("Drafts", "\\Drafts"),
            folder("Trash", "\\Trash"),
            folder("Archive", "\\Archive"),
        ],
        log: vec![],
    }))
}

pub async fn spawn_imap(state: SharedImap) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let st = state.clone();
            tokio::spawn(async move {
                let _ = imap_session(sock, st).await;
            });
        }
    });
    port
}

fn tokenize(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut had_q = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if in_q => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            '"' => {
                in_q = !in_q;
                had_q = true;
            }
            ' ' if !in_q => {
                if !cur.is_empty() || had_q {
                    out.push(std::mem::take(&mut cur));
                    had_q = false;
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() || had_q {
        out.push(cur);
    }
    out
}

fn parse_set(set: &str) -> Vec<u32> {
    let mut v = Vec::new();
    for part in set.split(',') {
        if let Some((a, b)) = part.split_once(':') {
            if let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) {
                v.extend(a..=b);
            }
        } else if let Ok(n) = part.parse() {
            v.push(n);
        }
    }
    v
}

fn header_block(raw: &[u8]) -> &[u8] {
    match raw.windows(4).position(|w| w == b"\r\n\r\n") {
        Some(i) => &raw[..i + 4],
        None => raw,
    }
}

fn header_value(raw: &[u8], name: &str) -> String {
    let hdr = String::from_utf8_lossy(header_block(raw)).to_string();
    for line in hdr.lines() {
        if let Some((n, v)) = line.split_once(':')
            && n.eq_ignore_ascii_case(name)
        {
            return v.trim().to_string();
        }
    }
    String::new()
}

fn matches(msg: &Msg, tokens: &[String]) -> bool {
    let text = String::from_utf8_lossy(&msg.raw).to_lowercase();
    let mut i = 0;
    while i < tokens.len() {
        let key = tokens[i].to_uppercase();
        let arg = tokens.get(i + 1).cloned().unwrap_or_default();
        match key.as_str() {
            "CHARSET" => i += 1,
            "ALL" => {}
            "UNSEEN" => {
                if msg.flags.contains("\\Seen") {
                    return false;
                }
            }
            "SEEN" => {
                if !msg.flags.contains("\\Seen") {
                    return false;
                }
            }
            "FLAGGED" => {
                if !msg.flags.contains("\\Flagged") {
                    return false;
                }
            }
            "DELETED" => {
                if !msg.flags.contains("\\Deleted") {
                    return false;
                }
            }
            "FROM" | "TO" | "SUBJECT" => {
                if !header_value(&msg.raw, &key).to_lowercase().contains(&arg.to_lowercase()) {
                    return false;
                }
                i += 1;
            }
            "TEXT" | "BODY" => {
                if !text.contains(&arg.to_lowercase()) {
                    return false;
                }
                i += 1;
            }
            "SINCE" | "BEFORE" => i += 1,
            "UID" => {
                if !parse_set(&arg).contains(&msg.uid) {
                    return false;
                }
                i += 1;
            }
            "HEADER" => {
                let val = tokens.get(i + 2).cloned().unwrap_or_default();
                if !header_value(&msg.raw, &arg).to_lowercase().contains(&val.to_lowercase()) {
                    return false;
                }
                i += 2;
            }
            other => panic!("fake IMAP: unsupported SEARCH key {other}"),
        }
        i += 1;
    }
    true
}

async fn imap_session(sock: TcpStream, state: SharedImap) -> std::io::Result<()> {
    let (rd, mut wr) = sock.into_split();
    let mut rd = BufReader::new(rd);
    wr.write_all(b"* OK IMAP4rev1 fake server ready\r\n").await?;
    let mut selected: Option<String> = None;
    let mut logged_in = false;
    let mut line = String::new();
    loop {
        line.clear();
        if rd.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let line_t = line.trim_end().to_string();
        let (tag, rest) = match line_t.split_once(' ') {
            Some(x) => x,
            None => continue,
        };
        let upper = rest.to_uppercase();
        let logged = if upper.starts_with("LOGIN") { format!("{tag} LOGIN <redacted>") } else { line_t.clone() };
        state.lock().expect("lock").log.push(logged);
        let mut out = String::new();
        let mut pre: Vec<u8> = Vec::new();
        if upper == "CAPABILITY" {
            out.push_str("* CAPABILITY IMAP4rev1 UIDPLUS MOVE SPECIAL-USE\r\n");
            out.push_str(&format!("{tag} OK done\r\n"));
        } else if upper.starts_with("LOGIN") {
            let args = tokenize(&rest[5..]);
            if args.len() == 2 && args[1] == PASSWORD {
                logged_in = true;
                out.push_str(&format!("{tag} OK [CAPABILITY IMAP4rev1 UIDPLUS MOVE] logged in\r\n"));
            } else {
                out.push_str(&format!("{tag} NO [AUTHENTICATIONFAILED] Invalid credentials\r\n"));
            }
        } else if !logged_in {
            out.push_str(&format!("{tag} BAD login first\r\n"));
        } else if upper.starts_with("LOGOUT") {
            wr.write_all(format!("* BYE bye\r\n{tag} OK logout\r\n").as_bytes()).await?;
            return Ok(());
        } else if upper.starts_with("LIST") {
            for f in &state.lock().expect("lock").folders {
                out.push_str(&format!("* LIST ({}) \"/\" \"{}\"\r\n", f.attrs, f.name));
            }
            out.push_str(&format!("{tag} OK list done\r\n"));
        } else if upper.starts_with("STATUS") {
            let args = tokenize(&rest[6..]);
            let st = state.lock().expect("lock");
            match st.folders.iter().find(|f| f.name == args[0]) {
                Some(f) => {
                    let unseen = f.msgs.iter().filter(|m| !m.flags.contains("\\Seen")).count();
                    out.push_str(&format!(
                        "* STATUS \"{}\" (MESSAGES {} UNSEEN {})\r\n{tag} OK done\r\n",
                        f.name,
                        f.msgs.len(),
                        unseen
                    ));
                }
                None => out.push_str(&format!("{tag} NO [NONEXISTENT] Unknown Mailbox\r\n")),
            }
        } else if upper.starts_with("SELECT") || upper.starts_with("EXAMINE") {
            let args = tokenize(&rest[7..]);
            let name = args.first().cloned().unwrap_or_default();
            let st = state.lock().expect("lock");
            let found =
                st.folders.iter().find(|f| f.name == name || (name.eq_ignore_ascii_case("INBOX") && f.name == "INBOX"));
            match found {
                Some(f) => {
                    selected = Some(f.name.clone());
                    out.push_str(&format!(
                        "* {} EXISTS\r\n* 0 RECENT\r\n* FLAGS (\\Seen \\Answered \\Flagged \\Deleted \\Draft)\r\n\
                         * OK [UIDVALIDITY 1] ok\r\n* OK [UIDNEXT {}] ok\r\n{tag} OK [READ-WRITE] selected\r\n",
                        f.msgs.len(),
                        f.next_uid
                    ));
                }
                None => out.push_str(&format!("{tag} NO [NONEXISTENT] Unknown Mailbox: {name}\r\n")),
            }
        } else if upper.starts_with("APPEND") {
            let open = rest.rfind('{').expect("literal");
            let close = rest.rfind('}').expect("literal end");
            let n: usize = rest[open + 1..close].trim_end_matches('+').parse().expect("size");
            let head = &rest[6..open];
            let args = tokenize(head);
            let folder = args[0].clone();
            let flags: BTreeSet<String> = head
                .find('(')
                .and_then(|a| head.rfind(')').map(|b| head[a + 1..b].to_string()))
                .map(|f| f.split_whitespace().map(str::to_string).collect())
                .unwrap_or_default();
            wr.write_all(b"+ go ahead\r\n").await?;
            let mut buf = vec![0u8; n];
            rd.read_exact(&mut buf).await?;
            let mut crlf = String::new();
            rd.read_line(&mut crlf).await?;
            let mut st = state.lock().expect("lock");
            match st.folders.iter_mut().find(|f| f.name == folder) {
                Some(f) => {
                    let uid = f.next_uid;
                    f.next_uid += 1;
                    f.msgs.push(Msg { uid, flags, raw: buf });
                    out.push_str(&format!("{tag} OK [APPENDUID 1 {uid}] appended\r\n"));
                }
                None => out.push_str(&format!("{tag} NO [TRYCREATE] no such mailbox\r\n")),
            }
        } else if upper.starts_with("UID ") {
            let cmd = &rest[4..];
            let cu = cmd.to_uppercase();
            let mut st = state.lock().expect("lock");
            let sel = selected.clone().unwrap_or_default();
            if sel.is_empty() {
                out.push_str(&format!("{tag} BAD no mailbox selected\r\n"));
            } else if cu.starts_with("SEARCH") {
                let toks = tokenize(&cmd[6..]);
                let f = st.folders.iter().find(|f| f.name == sel).expect("sel");
                let hits: Vec<String> =
                    f.msgs.iter().filter(|m| matches(m, &toks)).map(|m| m.uid.to_string()).collect();
                out.push_str(&format!("* SEARCH {}\r\n{tag} OK done\r\n", hits.join(" ")));
            } else if cu.starts_with("FETCH") {
                let args = &cmd[5..].trim_start();
                let (set, items) = args.split_once(' ').expect("fetch items");
                let uids = parse_set(set);
                let f = st.folders.iter().find(|f| f.name == sel).expect("sel");
                let mut resp: Vec<u8> = Vec::new();
                for (idx, m) in f.msgs.iter().enumerate() {
                    if !uids.contains(&m.uid) {
                        continue;
                    }
                    let mut parts: Vec<Vec<u8>> = vec![format!("UID {}", m.uid).into_bytes()];
                    if items.contains("FLAGS") {
                        let fl: Vec<&str> = m.flags.iter().map(String::as_str).collect();
                        parts.push(format!("FLAGS ({})", fl.join(" ")).into_bytes());
                    }
                    if items.contains("RFC822.SIZE") {
                        parts.push(format!("RFC822.SIZE {}", m.raw.len()).into_bytes());
                    }
                    if items.contains("INTERNALDATE") {
                        parts.push(b"INTERNALDATE \"01-Dec-2026 09:30:00 +0000\"".to_vec());
                    }
                    if items.contains("BODYSTRUCTURE") {
                        let attach = String::from_utf8_lossy(&m.raw).contains("Content-Disposition: attachment");
                        let bs = if attach {
                            "BODYSTRUCTURE ((\"TEXT\" \"PLAIN\" (\"CHARSET\" \"utf-8\") NIL NIL \"7BIT\" 10 1)\
                             (\"APPLICATION\" \"PDF\" (\"NAME\" \"c.pdf\") NIL NIL \"BASE64\" 20 NIL (\"ATTACHMENT\" (\"FILENAME\" \"c.pdf\")) NIL) \"MIXED\")"
                        } else {
                            "BODYSTRUCTURE (\"TEXT\" \"PLAIN\" (\"CHARSET\" \"utf-8\") NIL NIL \"7BIT\" 10 1)"
                        };
                        parts.push(bs.as_bytes().to_vec());
                    }
                    if items.contains("BODY.PEEK[HEADER") {
                        let h = header_block(&m.raw);
                        let mut p = format!(
                            "BODY[HEADER.FIELDS (FROM TO CC SUBJECT DATE MESSAGE-ID REPLY-TO)] {{{}}}\r\n",
                            h.len()
                        )
                        .into_bytes();
                        p.extend_from_slice(h);
                        parts.push(p);
                    }
                    if items.contains("BODY.PEEK[]") {
                        let mut p = format!("BODY[] {{{}}}\r\n", m.raw.len()).into_bytes();
                        p.extend_from_slice(&m.raw);
                        parts.push(p);
                    }
                    resp.extend_from_slice(format!("* {} FETCH (", idx + 1).as_bytes());
                    for (i, p) in parts.iter().enumerate() {
                        if i > 0 {
                            resp.push(b' ');
                        }
                        resp.extend_from_slice(p);
                    }
                    resp.extend_from_slice(b")\r\n");
                }
                pre.extend_from_slice(&resp);
                out.push_str(&format!("{tag} OK fetch done\r\n"));
            } else if cu.starts_with("STORE") {
                let toks: Vec<&str> = cmd[5..].trim_start().splitn(3, ' ').collect();
                let uids = parse_set(toks[0]);
                let add = toks[1].starts_with('+');
                let flags: Vec<String> =
                    toks[2].trim_matches(|c| c == '(' || c == ')').split_whitespace().map(str::to_string).collect();
                let f = st.folders.iter_mut().find(|f| f.name == sel).expect("sel");
                for m in f.msgs.iter_mut().filter(|m| uids.contains(&m.uid)) {
                    for fl in &flags {
                        if add {
                            m.flags.insert(fl.clone());
                        } else {
                            m.flags.remove(fl);
                        }
                    }
                }
                out.push_str(&format!("{tag} OK stored\r\n"));
            } else if cu.starts_with("MOVE") || cu.starts_with("COPY") {
                let is_move = cu.starts_with("MOVE");
                let args = tokenize(&cmd[4..]);
                let uids = parse_set(&args[0]);
                let dest = args[1].clone();
                if !st.folders.iter().any(|f| f.name == dest) {
                    out.push_str(&format!("{tag} NO [TRYCREATE] no such mailbox\r\n"));
                } else {
                    let moved: Vec<Msg>;
                    {
                        let f = st.folders.iter_mut().find(|f| f.name == sel).expect("sel");
                        if is_move {
                            let (m, keep): (Vec<Msg>, Vec<Msg>) = f.msgs.drain(..).partition(|m| uids.contains(&m.uid));
                            f.msgs = keep;
                            moved = m;
                        } else {
                            moved = f.msgs.iter().filter(|m| uids.contains(&m.uid)).cloned().collect();
                        }
                    }
                    let d = st.folders.iter_mut().find(|f| f.name == dest).expect("dest");
                    for mut m in moved {
                        m.uid = d.next_uid;
                        d.next_uid += 1;
                        d.msgs.push(m);
                    }
                    out.push_str(&format!("{tag} OK done\r\n"));
                }
            } else if cu.starts_with("EXPUNGE") {
                let uids = parse_set(cmd[7..].trim());
                let f = st.folders.iter_mut().find(|f| f.name == sel).expect("sel");
                f.msgs.retain(|m| !(uids.contains(&m.uid) && m.flags.contains("\\Deleted")));
                out.push_str(&format!("{tag} OK expunged\r\n"));
            } else {
                out.push_str(&format!("{tag} BAD unsupported UID command\r\n"));
            }
        } else {
            out.push_str(&format!("{tag} BAD unsupported command: {rest}\r\n"));
        }
        wr.write_all(&pre).await?;
        wr.write_all(out.as_bytes()).await?;
    }
}

// ---------------------------------------------------------------------------------------------
// SMTP
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct SmtpMessage {
    pub from: String,
    pub rcpt: Vec<String>,
    pub data: String,
}

pub type SharedSmtp = Arc<Mutex<Vec<SmtpMessage>>>;

pub async fn spawn_smtp(store: SharedSmtp) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let st = store.clone();
            tokio::spawn(async move {
                let _ = smtp_session(sock, st).await;
            });
        }
    });
    port
}

async fn smtp_session(sock: TcpStream, store: SharedSmtp) -> std::io::Result<()> {
    let (rd, mut wr) = sock.into_split();
    let mut rd = BufReader::new(rd);
    wr.write_all(b"220 fake ESMTP ready\r\n").await?;
    let mut cur = SmtpMessage::default();
    let mut line = String::new();
    loop {
        line.clear();
        if rd.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let l = line.trim_end();
        let u = l.to_uppercase();
        if u.starts_with("EHLO") || u.starts_with("HELO") {
            wr.write_all(b"250-fake\r\n250-AUTH PLAIN LOGIN\r\n250 8BITMIME\r\n").await?;
        } else if u.starts_with("AUTH PLAIN") {
            use base64::Engine as _;
            let b64 = l[10..].trim();
            let decoded = base64::engine::general_purpose::STANDARD.decode(b64).unwrap_or_default();
            if String::from_utf8_lossy(&decoded).ends_with(PASSWORD) {
                wr.write_all(b"235 2.7.0 authenticated\r\n").await?;
            } else {
                wr.write_all(b"535 5.7.8 authentication failed\r\n").await?;
            }
        } else if u.starts_with("MAIL FROM") {
            cur = SmtpMessage { from: l[10..].trim().to_string(), ..Default::default() };
            wr.write_all(b"250 ok\r\n").await?;
        } else if u.starts_with("RCPT TO") {
            cur.rcpt.push(l[8..].trim().trim_matches(|c| c == '<' || c == '>').to_string());
            wr.write_all(b"250 ok\r\n").await?;
        } else if u == "DATA" {
            wr.write_all(b"354 go\r\n").await?;
            let mut data = String::new();
            loop {
                let mut dl = String::new();
                if rd.read_line(&mut dl).await? == 0 {
                    return Ok(());
                }
                if dl == ".\r\n" {
                    break;
                }
                data.push_str(dl.strip_prefix('.').filter(|_| dl.starts_with("..")).unwrap_or(&dl));
            }
            cur.data = data;
            store.lock().expect("lock").push(std::mem::take(&mut cur));
            wr.write_all(b"250 queued\r\n").await?;
        } else if u == "QUIT" {
            wr.write_all(b"221 bye\r\n").await?;
            return Ok(());
        } else {
            wr.write_all(b"250 ok\r\n").await?;
        }
    }
}
