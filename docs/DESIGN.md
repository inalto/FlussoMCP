# FlussoMCP — design

Questo documento è il contratto condiviso tra tutti i componenti. Chi implementa un pezzo lo legge per intero e non ne cambia le interfacce senza aggiornarlo.

## 1. Cos'è

FlussoMCP è un'app desktop (Windows, Linux, macOS) che espone a una IA, tramite **MCP**, funzionalità sul mondo dell'utente (email, cartelle locali e remote) tenendo l'utente al comando: ogni azione **esecutiva** (che scrive, invia, sposta, cancella) finisce in una **coda di approvazione**. Le letture passano subito ma vengono registrate. L'utente può attivare l'auto-approvazione in modo mirato.

Anti-obiettivi: nessuna azione esecutiva deve poter partire senza una decisione tracciabile (utente, regola o auto-approvazione esplicita); nessun segreto in chiaro nel database o nei log; il server MCP non deve essere raggiungibile dalla rete se l'utente non lo chiede.

## 2. Scelte tecniche

| Tema | Scelta | Perché |
|---|---|---|
| Shell desktop | **Tauri 2** (backend Rust, UI nel webview di sistema) | binari piccoli, tray e notifiche native, UI curata |
| UI | React + TypeScript + Vite + Tailwind CSS v4, Radix UI (primitive accessibili), lucide-react, TanStack Query | ergonomia e accessibilità senza reinventare i controlli |
| Archivio | SQLite via `rusqlite` (feature `bundled`), migrazioni versionate con `PRAGMA user_version` | richiesto; nessuna dipendenza di sistema |
| MCP | server **Streamable HTTP** scritto a mano su `axum` (JSON-RPC 2.0, risposte `application/json`), più un ponte **stdio** (`flusso-bridge`) | controllo totale su auth per chiave, filtro per tag e attese lunghe; il ponte serve ai client che parlano solo stdio |
| Email | IMAP (lettura, bozze, spostamenti, flag) + SMTP (invio) con TLS rustls; `mail-parser` per il parsing, `lettre` per SMTP | "scrivere" richiede SMTP per l'invio reale e IMAP APPEND per bozze/Inviata |
| Cartelle remote | Nextcloud via WebDAV; Google Drive via API v3 con OAuth (client id/secret forniti dall'utente, flusso loopback + PKCE) | niente SDK pesanti: `reqwest` con rustls |
| Segreti | tabella `secrets` cifrata XChaCha20-Poly1305; chiave master nel portachiavi di sistema (`keyring`) con ripiego su file `master.key` (permessi 0600) nella cartella dati | il DB e i backup non contengono mai segreti in chiaro |
| Runtime | `tokio`; errori con `thiserror` nelle librerie, `anyhow` solo nei binari | |

Le versioni delle dipendenze si prendono con `cargo add` / `npm install` (ultima stabile), non a memoria. In caso di dubbio su una API si consulta docs.rs.

## 3. Struttura del repository

```
Cargo.toml                 workspace
crates/flusso-core/        modelli, store SQLite, segreti, export/import/backup, trait dei backend, eventi
crates/flusso-mail/        implementa MailBackend (IMAP + SMTP)
crates/flusso-files/       implementa StorageBackend (locale, WebDAV, Google Drive) + OAuth Google
crates/flusso-engine/      catalogo strumenti, motore di approvazione, esecutore, linee guida, server MCP HTTP
crates/flusso-bridge/      binario stdio <-> HTTP
src-tauri/                 app desktop: comandi Tauri, tray, notifiche, avvio del server
src/                       frontend React
assets/                    kit di brand (già presente, non modificare)
docs/DESIGN.md             questo file
```

Dipendenze tra crate: `mail`, `files`, `engine`, `bridge` dipendono **solo** da `core` (bridge da niente). `src-tauri` dipende da tutti e fa il cablaggio. L'engine riceve `Arc<dyn MailBackend>` e `Arc<dyn StorageBackend>`.

## 4. Modello dati (SQLite)

Id: stringhe UUID v7 (ordinabili). Date: testo RFC 3339 UTC. JSON: colonne TEXT.

- `settings(key PK, value JSON)` — `server.port` (7411), `server.bind_lan` (false), `server.paused` (false), `approval.wait_seconds` (30, max 45: the engine never holds a call longer than that), `approval.expire_hours` (24), `approval.auto_all_until` (null | RFC3339 | `"forever"`), `ui.theme` (`system|light|dark`), `ui.language` (`it|en`), `backup.auto` (true), `backup.keep` (7), `app.close_to_tray` (true), `notifications.enabled` (true), `updates.auto_check` (true), `updates.skipped_version` (null | versione).
- `tags(id, name UNIQUE, color, description, builtin)` — predefiniti: `email`, `file`, `sistema`.
- `taggings(tag_id, target_kind, target_id, PK tutte e tre)` — `target_kind` ∈ `tool | mail_account | folder | guideline`. Per i tool `target_id` è il nome del tool.
- `mail_accounts(id, name, email, display_name, username, imap_host, imap_port, imap_security, smtp_host, smtp_port, smtp_security, secret_ref, signature, can_send, enabled, last_check_at, last_check_ok, last_check_error, created_at, updated_at)` — security ∈ `tls | starttls | none`.
- `categories(id, name UNIQUE, icon, color, sort)` — categorie delle cartelle (predefinite: Documenti, Progetti, Archivio).
- `folders(id, category_id FK, name, provider, config JSON, access, enabled, secret_ref, created_at, updated_at)` — `provider` ∈ `local | webdav | gdrive`; `access` ∈ `read | read_write`; `config`: local `{path}`, webdav `{base_url, username, root_path}`, gdrive `{client_id, root_folder_id, account_email}`.
- `api_keys(id, name, prefix, hash, scopes JSON, note, expires_at, last_used_at, revoked_at, created_at)` — la chiave è `flusso_` + 40 caratteri base62; si salva solo SHA-256 e i primi 12 caratteri come `prefix`. Il valore completo si mostra una volta sola.
- `tool_settings(tool PK, enabled, approval)` — `approval` ∈ `ask | auto | block` (solo per tool esecutivi; default `ask`).
- `auto_rules(id, tool, api_key_id NULL, resource_kind NULL, resource_id NULL, note, enabled, created_at, hits)` — "approva sempre azioni come questa".
- `actions(id, created_at, api_key_id, api_key_name, tool, args JSON, original_args JSON NULL, summary, preview JSON, resource_kind NULL, resource_id NULL, resource_label NULL, status, decided_at, decided_by, decision_note, result JSON, error, executed_at, expires_at)` — `status` ∈ `pending | approved | executing | done | failed | rejected | expired | cancelled`; `decided_by` ∈ `user | auto | rule:<id> | key | system`.
- `activity(id, ts, api_key_id, api_key_name, kind, tool, summary, ok, error, duration_ms, action_id NULL)` — `kind` ∈ `read | execute | auth | system`.
- `guidelines(id, title, body, scope, enabled, sort, created_at, updated_at)` — `scope` ∈ `global | tags`; i tag stanno in `taggings`.
- `secrets(ref PK, nonce, ciphertext, updated_at)`.

### Scope delle chiavi API

```
ApiKeyScopes {
  tools:         Selector,   // All | Tags([tag_id]) | Only([nome tool])
  mail_accounts: Selector,   // All | Tags([tag_id]) | Only([id]) | None
  folders:       Selector,   // All | Tags([tag_id]) | Only([id]) | None
  allow_execute: bool,       // false = chiave di sola lettura
  approval:      KeyApproval // Inherit | AlwaysAsk | AutoApprove
}
```
Gli strumenti di sistema (`flusso_*`) sono sempre visibili. Serializzazione JSON: enum con tag `{"mode":"all"}`, `{"mode":"tags","ids":[...]}`, `{"mode":"only","ids":[...]}`, `{"mode":"none"}`; `approval` come stringa snake_case.

## 5. Strumenti MCP

`kind`: R = lettura (subito, registrata), X = esecutiva (passa dal motore di approvazione).

| Tool | Kind | Tag |
|---|---|---|
| `mail_list_accounts` | R | email |
| `mail_list_folders` | R | email |
| `mail_search` (account, cartella, testo, da, a, data, non letti, limite) | R | email |
| `mail_read` (account, cartella, uid; corpo testo/HTML ripulito, elenco allegati) | R | email |
| `mail_send` | X | email |
| `mail_reply` (rispondi / rispondi a tutti / inoltra, cita l'originale) | X | email |
| `mail_save_draft` | X | email |
| `mail_move` | X | email |
| `mail_set_flags` (letto, importante) | X | email |
| `mail_delete` (sposta nel cestino) | X | email |
| `files_list_roots` | R | file |
| `files_list` | R | file |
| `files_read` (testo; limite dimensione; binari come base64 su richiesta) | R | file |
| `files_search` (nome e, per il locale, contenuto) | R | file |
| `files_write` (crea/sovrascrive; anteprima diff) | X | file |
| `files_mkdir` | X | file |
| `files_move` (rinomina/sposta nella stessa radice) | X | file |
| `files_delete` | X | file |
| `flusso_guidelines` | R | sistema |
| `flusso_action_status` (id) | R | sistema |
| `flusso_pending_actions` | R | sistema |
| `flusso_cancel_action` (id; solo azioni create dalla stessa chiave) | R | sistema |

Ogni tool ha titolo e descrizione (in inglese, per l'IA) e `inputSchema` JSON Schema. I percorsi dei file sono sempre **relativi alla radice** (`folder` = id o nome della cartella configurata); `..`, percorsi assoluti e link simbolici che escono dalla radice vanno rifiutati.

### Regole del motore di approvazione

Per una chiamata a un tool X, nell'ordine:
1. server in pausa → errore; tool disabilitato o `block` → errore; chiave senza `allow_execute` → errore; risorsa fuori scope o cartella in sola lettura → errore.
2. si valida l'input e si costruisce `summary` + `preview` (email resa, diff del file, operazione).
3. decisione automatica se: chiave `AutoApprove`; oppure (chiave non `AlwaysAsk`) e una tra: `approval.auto_all_until` attiva, tool con `approval = auto`, una `auto_rule` abilitata che combacia. In quel caso l'azione viene comunque salvata (`decided_by` = `auto`/`rule:<id>`/`key`) ed eseguita subito.
4. altrimenti l'azione è `pending`: evento alla UI, notifica, e la chiamata **attende** fino a `approval.wait_seconds` (al massimo 45 s per chiamata, sotto il timeout di 60 s dei client MCP più comuni). Se l'utente decide in tempo, la risposta contiene l'esito. Altrimenti la risposta dice `pending` con l'`action_id` e spiega di usare `flusso_action_status`.
5. approvazione → `executing` → `done`/`failed` con risultato. Rifiuto → `rejected`, la nota dell'utente torna all'IA. L'utente può **modificare gli argomenti prima di approvare** (si conserva `original_args`, si rivalida e si rigenera l'anteprima; la risposta all'IA dice che sono stati modificati).
6. le azioni `pending` oltre `expires_at` diventano `expired`. Al riavvio, eventuali `executing` rimaste diventano `failed` ("interrotta").
7. prima di eseguire un'azione approvata si ricontrolla che la chiave esista, non sia revocata o scaduta, possa ancora usare lo strumento e la risorsa, e che lo stato mostrato nell'anteprima sia ancora vero (file da creare ancora assente, file da sovrascrivere non modificato, cestino invece di eliminazione definitiva, tipo file/cartella invariato). Altrimenti l'azione fallisce senza effetti e va richiesta di nuovo. Revocare o eliminare una chiave annulla le sue azioni in attesa; ripristinare un backup annulla le azioni non concluse al momento del backup.

Un'azione non può mai essere eseguita due volte: il passaggio `pending → approved` è una UPDATE condizionata sullo stato.

### Linee guida e tag

- Le linee guida `global` e quelle con tag visibili alla chiave finiscono in `initialize.result.instructions`.
- Alla descrizione di ogni tool in `tools/list` si aggiungono le linee guida che condividono almeno un tag col tool (sezione `Guidelines:`).
- `flusso_guidelines` le restituisce tutte (filtrabili per tag); ogni linea guida abilitata è anche un MCP `prompt`.
- Filtro per argomento lato client: `POST /mcp?tags=email,lavoro` (nomi dei tag) restringe gli strumenti elencati a quelli con almeno uno dei tag.

## 6. Server MCP

- `POST /mcp` — JSON-RPC 2.0 (anche batch). Metodi: `initialize`, `notifications/initialized` (202), `ping`, `tools/list`, `tools/call`, `prompts/list`, `prompts/get`, `resources/list` (vuoto), `logging/setLevel` (no-op). Versioni protocollo accettate: `2025-06-18`, `2025-03-26`, `2024-11-05` (si risponde con quella chiesta se supportata, altrimenti l'ultima).
- `GET /mcp` → 405. `GET /health` → `{status, version, paused}` senza autenticazione.
- Auth: `Authorization: Bearer flusso_…`; chiave mancante/errata/revocata/scaduta → 401 con `WWW-Authenticate`. Confronto in tempo costante sull'hash.
- Bind: `127.0.0.1` (default) oppure `0.0.0.0` se `server.bind_lan`. Se l'header `Origin` è presente e non è locale → 403 (difesa da DNS rebinding).
- Errori dei tool: `result.isError = true` con testo leggibile; errori di protocollo: codici JSON-RPC.
- Risultati dei tool: `content[0].text` = JSON leggibile + `structuredContent`.
- `flusso-bridge`: legge JSON-RPC riga per riga da stdin, fa POST al server, scrive la risposta su stdout. Parametri `--url` / `--key` o variabili `FLUSSO_URL` / `FLUSSO_API_KEY`. Log solo su stderr.

## 7. Backend (trait in `flusso-core`)

`MailBackend` e `StorageBackend` sono `#[async_trait]`, `Send + Sync`, senza stato per account: ricevono la configurazione (`MailAccount` / `Folder`) e il segreto già decifrato a ogni chiamata. Devono coprire: test di connessione, tutte le operazioni dei tool della sezione 5, e per lo storage `stat`/lettura del contenuto precedente (serve per il diff). Timeout su ogni operazione di rete. Il backend Google Drive rinnova il token e restituisce il nuovo segreto da salvare tramite un callback/valore di ritorno definito nel trait.

## 8. Configurazione: export, import, backup

- **Export**: file JSON `*.flusso.json` con `format_version`, impostazioni, tag, account, categorie, cartelle, chiavi API (hash), policy dei tool, regole, linee guida. I segreti sono esclusi; con una passphrase si includono cifrati (Argon2id → XChaCha20-Poly1305).
- **Import**: anteprima (quanti elementi per tipo, conflitti, avvisi di sicurezza) e poi modalità `merge` (aggiunge/aggiorna per id) o `replace` (sostituisce la configurazione; la storia di azioni e attività resta). Transazione unica. Un file importato non può indebolire la sicurezza da solo: `server.bind_lan` non viene mai importato, le chiavi API arrivano senza approvazione automatica e non sostituiscono chiavi esistenti diverse, la password salvata di un account o di una cartella il cui server cambia viene scartata; regole automatiche, politiche `auto` e chiavi con azioni esecutive sono elencate negli avvisi.
- **Backup**: copia consistente del DB con `VACUUM INTO` in `<dati>/backups/flusso-YYYYMMDD-HHMMSS.db`; automatico una volta al giorno all'avvio, conserva gli ultimi `backup.keep`. Ripristino da elenco (richiede riavvio dell'app).

## 9. Interfaccia

Lingua predefinita italiano (dizionario `it`/`en`). Tema chiaro e scuro, seguendo il sistema. Marca: petrolio `#0B6E79`, petrolio chiaro `#4FC3CC`, ardesia `#1C232E`, ambra `#F59E0B` per "in attesa". Space Grotesk (da `assets/font/web`) per titoli e numeri; font di sistema per il testo; monospace per codice e percorsi. Marchio e icone da `assets/`.

Navigazione laterale:
1. **Coda** (schermata iniziale) — elenco a sinistra, dettaglio a destra. Ogni voce: icona del tipo, riassunto in una riga, chiave che l'ha chiesta, tempo. Dettaglio: anteprima vera (email resa come email, diff del file, operazione), argomenti grezzi ripiegati, linee guida applicate. Azioni: Approva (`A`), Rifiuta con motivo (`R`), Modifica e approva (`E`), "Approva sempre azioni come questa" (crea una regola), selezione multipla e approvazione in blocco, navigazione `J`/`K`. In alto: interruttore auto-approvazione (15 min / 1 ora / finché non la spengo) con conto alla rovescia ben visibile, e **Pausa** (ferma il server MCP). Filtri per stato, tag, chiave. Stato vuoto curato.
2. **Attività** — registro di letture ed esecuzioni, filtri, dettaglio, export CSV.
3. **Email** — account: aggiunta guidata con preset dei provider comuni e "Prova connessione", tag, abilita/disabilita.
4. **Cartelle** — raggruppate per categoria; aggiungi/rimuovi categorie e cartelle (locale con selettore nativo, Nextcloud, Google Drive con collegamento OAuth), accesso lettura/scrittura, tag.
5. **Strumenti** — catalogo dei tool raggruppato per tag, con interruttore e policy (chiedi / auto / blocca), tag assegnabili, regole automatiche attive.
6. **Linee guida** — elenco ordinabile, editor con ambito (globale o tag), anteprima di come arrivano all'IA.
7. **Tag** — crea, colora, rinomina; conteggi d'uso.
8. **Chiavi e connessione** — creazione guidata della chiave con permessi; valore mostrato una volta con copia; stato del server; snippet pronti per Claude Desktop, Claude Code, Cursor e client HTTP generici.
9. **Impostazioni** — server (porta, LAN), approvazione (attesa, scadenza), aspetto, notifiche, export/import, backup.

Trasversali: palette comandi `Ctrl/Cmd+K`, scorciatoie elencate con `?`, toast con annulla dove ha senso, conferma per le azioni distruttive, focus visibile, contrasto AA, `prefers-reduced-motion` rispettato. Tray con pallino ambra quando ci sono azioni in attesa, menu (Apri, Pausa, Esci); chiudere la finestra lascia l'app nella tray.

Il frontend parla col backend solo tramite `src/lib/api/` (comandi tipizzati + eventi `queue-changed`, `activity-added`, `server-status`, `settings-changed`). Fuori da Tauri (browser, `npm run dev`) lo stesso modulo usa un **mock in memoria** con dati realistici, così l'interfaccia si può sviluppare e verificare senza il backend.

## 9.1 Aggiornamenti dell'app

Il controllo, il download e la verifica della firma avvengono nel backend (`src-tauri/src/updater.rs`, plugin ufficiale `tauri-plugin-updater`), mai nel webview: la CSP non cambia e il webview non ha permessi sull'updater. Endpoint: `latest.json` dell'ultima release GitHub; pacchetti firmati minisign (chiave pubblica in `tauri.conf.json`, privata solo nel secret `TAURI_SIGNING_PRIVATE_KEY`), versione legata alla firma.

- Stati: `idle | checking | available | downloading | ready | installing | up_to_date | error | unsupported`, evento `update-status` a ogni cambio; `update-open` chiede alla UI di mostrare il dialogo (voce della tray).
- Controllo automatico (solo build di release, se `updates.auto_check`): dopo pochi secondi dall'avvio e ogni 6 ore. Non installa mai; i suoi errori sono solo nel log; non annuncia `updates.skipped_version`. Il controllo manuale ignora la versione saltata e mostra gli errori.
- Nuova versione con finestra nascosta o non in primo piano: una notifica per versione (se `notifications.enabled`) e la voce «Aggiornamento disponibile…» nella tray.
- `update_install` solo da `available` (o da un errore di installazione): rifiuta se ci sono azioni `approved`/`executing` (il riavvio le interromperebbe). Da quel momento il motore tiene **sospese le approvazioni** (`Engine::hold_approvals`): l'utente non può approvare e niente viene approvato in automatico (chiave, politica dello strumento, auto-approva, regole: la chiamata resta `pending`). Poi scarica con avanzamento (nessun limite di tempo totale, solo connessione 20 s e stallo 60 s), verifica la firma, ferma il server MCP, aspetta (al massimo 30 s) che le azioni già approvate finiscano, installa e riavvia; se qualcosa va storto la sospensione cade e il server riparte. Le azioni `pending` restano nel database. Durante l'installazione «Esci», la chiusura della finestra, la palette e l'uscita da sistema (Cmd+Q su macOS) non interrompono.
- Un controllo manuale arrivato durante quello automatico lo aspetta e poi controlla davvero; dopo un'installazione fallita il controllo automatico continua (una release più nuova sostituisce l'errore); accendere `updates.auto_check` fa partire un controllo subito.
- Windows: un client IA stdio tiene aperto `flusso-bridge.exe`; l'installer NSIS (hook in `src-tauri/windows/installer-hooks.nsh`) lo rinomina prima di copiare quello nuovo, che altrimenti non si potrebbe sovrascrivere.
- Linux non AppImage (variabile `APPIMAGE` assente) e build di sviluppo: stato `unsupported` con la pagina della release.
- UI: «Aggiornamento disponibile · vX.Y.Z» nel piede della barra laterale, dialogo (aperto da solo una volta per versione e mai sopra un altro dialogo), sezione Impostazioni › Aggiornamenti, voce di palette «Controlla aggiornamenti».

## 10. Verifica

- `cargo test --workspace`: store e migrazioni, segreti, export/import, motore di approvazione (tutte le regole della sezione 5), server MCP end-to-end su DB temporaneo e cartella locale temporanea, sicurezza dei percorsi.
- `npm run build` (typecheck incluso) e `npm run lint`.
- CI GitHub Actions su Windows, Linux, macOS.
- IMAP/SMTP, Nextcloud e Google Drive non hanno server di prova: vanno coperti con test unitari sulla logica (parsing, costruzione messaggi, percorsi) e dichiarati come non verificati dal vivo.
