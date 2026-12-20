<p align="center">
  <img src="assets/png/wordmark-320h.png" alt="FlussoMCP" height="80">
</p>

# FlussoMCP

**English summary.** FlussoMCP is a desktop app (Windows, Linux, macOS; built with Tauri 2 and Rust) that
exposes your email, local folders and remote folders to an AI assistant through the Model Context Protocol (MCP).
Every action that writes, sends, moves or deletes goes into an **approval queue** that you control; reads are
served immediately and logged. Configuration and data live in a local SQLite database. Client setup: MCP over
HTTP with a bearer API key, or over stdio through the `flusso-bridge` helper binary included in this repository.

---

FlussoMCP è un'app desktop (Windows, Linux, macOS) che espone a un'IA, tramite **MCP**, funzionalità sul mondo
dell'utente — email, cartelle locali e remote — tenendo l'utente al comando. Ogni azione **esecutiva** (che scrive,
invia, sposta, cancella) finisce in una **coda di approvazione**. Le letture passano subito ma vengono registrate.
L'auto-approvazione si può attivare in modo mirato, per un tempo limitato.

## Funzionalità

- **Coda di approvazione**: elenco delle azioni in attesa con anteprima reale (email resa come email, diff del file,
  operazione), argomenti grezzi ripiegati e linee guida applicate. Approva, rifiuta con motivo, modifica e approva,
  approvazione multipla, navigazione da tastiera.
- **Auto-approvazione** a tempo (15 minuti, 1 ora, finché non la spengo) con conto alla rovescia visibile, e
  **Pausa** che ferma il server MCP.
- **Regole**: "approva sempre azioni come questa", per strumento, chiave, risorsa.
- **Email (IMAP / SMTP)**: più account; lettura, ricerca, cartelle, bozze, risposte e inoltri, spostamenti, flag,
  invio e spostamento nel cestino. Prova di connessione dalla procedura di aggiunta.
- **Cartelle**: locali (con selettore nativo), **Nextcloud** via WebDAV, **Google Drive** con collegamento OAuth
  (client id e secret forniti dall'utente, loopback + PKCE). Raggruppate per categoria, accesso in sola lettura o
  lettura/scrittura, percorsi sempre relativi alla radice.
- **Chiavi API** con permessi: strumenti visibili (tutti, per tag o selezionati), accesso a account e cartelle,
  possibilità di eseguire o solo leggere, politica di approvazione propria. Il valore completo si mostra una volta.
- **Strumenti e tag**: catalogo raggruppato per tag, con interruttore e politica per strumento (chiedi / auto /
  blocca). I tag si assegnano a strumenti, account, cartelle e linee guida per filtrare per argomento.
- **Linee guida**: testi ordinabili, con ambito globale o per tag, che arrivano all'IA come istruzioni e come
  parte della descrizione degli strumenti. Anteprima di ciò che riceve ciascuna chiave.
- **Attività**: registro di letture ed esecuzioni con filtri ed esportazione CSV.
- **Configurazione completa**: esporta, importa (anteprima, poi modalità *unisci* o *sostituisci*), backup automatico
  giornaliero con rotazione e ripristino. Nell'esportazione i segreti sono esclusi, salvo passphrase.
- **Interfaccia**: italiano e inglese, tema chiaro e scuro seguendo il sistema, palette comandi `Ctrl/Cmd+K`,
  icona nella tray con segnalazione delle azioni in attesa, chiusura della finestra che lascia l'app nella tray.
- **Telegram**: un bot tuo ti avvisa delle azioni in attesa e ti fa approvare o rifiutare dal telefono; se lo
  permetti, l'IA può leggere le chat che scegli e proporre messaggi, che partono solo dopo la tua approvazione
  (vedi [Telegram](#telegram)).
- **Aggiornamenti approvati da te**: l'app avvisa quando su GitHub c'è una nuova release e si aggiorna solo quando
  premi «Aggiorna e riavvia» (vedi [Aggiornamenti](#aggiornamenti)).

## Aggiornamenti

- **Controllo**: qualche secondo dopo l'avvio e poi ogni 6 ore l'app scarica
  `https://github.com/inalto/FlussoMCP/releases/latest/download/latest.json` (unico contatto con l'esterno; si spegne
  in Impostazioni › Aggiornamenti, dove c'è anche «Controlla ora»). Il controllo automatico non installa mai nulla,
  non mostra errori (finiscono nel log) e non ripropone una versione che hai saltato. Le build di sviluppo non
  controllano da sole.
- **Avviso**: nella barra laterale compare «Aggiornamento disponibile · vX.Y.Z»; la prima volta si apre anche la
  finestra con versione, data e note della release. Se l'app è nascosta arriva una notifica (se le notifiche sono
  attive) e la voce «Aggiornamento disponibile…» nel menu della tray. Puoi scegliere «Aggiorna e riavvia», «Più
  tardi» o «Salta questa versione».
- **Installazione**: il pacchetto viene scaricato con una barra di avanzamento, l'app ne **verifica la firma**, ferma
  il server MCP, installa e si riapre. Non parte se un'azione approvata è ancora in esecuzione e, da quando premi
  «Aggiorna e riavvia», nessuna azione viene approvata (nemmeno in automatico) fino al riavvio; le azioni in attesa
  restano in coda e le ritrovi dopo il riavvio. Su Windows un client IA che usa il bridge stdio può restare aperto.
- **Piattaforme**: aggiornamento dall'app su Windows (installer NSIS, modalità passiva; anche MSI), macOS
  (`.app.tar.gz`) e Linux **AppImage**. Con i pacchetti deb/rpm l'app avvisa e apre la pagina della release, da cui
  scaricare il nuovo pacchetto.
- **Firma**: i pacchetti di aggiornamento sono firmati con una chiave minisign. La chiave pubblica è in
  `src-tauri/tauri.conf.json` (`plugins.updater.pubkey`); quella privata **non è nel repository**: sta nel secret
  GitHub `TAURI_SIGNING_PRIVATE_KEY` (con la sua password in `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`) e la usa solo il
  workflow di release. La firma lega anche il numero di versione (`requireSignedVersion`), così una risposta
  manipolata non può far installare una release vecchia.
- **Firma macOS**: su macOS l'app, `flusso-bridge`, i pacchetti di aggiornamento e i DMG sono firmati con il
  certificato Developer ID Application di Martini Multimedia s.a.s. e notarizzati da Apple, quindi Gatekeeper non
  chiede conferma. Il workflow usa i secret `APPLE_CERTIFICATE` (il `.p12` con certificato e chiave privata, in
  base64), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_ID` e `APPLE_PASSWORD` (password specifica per app dell'account
  Apple); se ne manca uno si ferma prima di compilare, e se l'app non risulta firmata e notarizzata la release resta
  in bozza. Gli installer per Windows **non** sono firmati con un certificato Authenticode: SmartScreen chiede
  conferma alla prima installazione.
- **Release**: il workflow `.github/workflows/release.yml` crea una release in bozza, compila in parallelo i quattro
  pacchetti (Windows x64, Linux x64, macOS Apple Silicon e Intel) caricando installer, pacchetti di aggiornamento e
  file `.sig`, poi un ultimo job costruisce `latest.json` dalle firme (`scripts/updater-manifest.mjs`), controlla che
  ci siano tutte le piattaforme con un pacchetto firmato per la versione del tag, verifica ogni pacchetto con la
  chiave pubblica dell'app e solo allora pubblica la release (una release più vecchia non diventa mai «latest»). Il
  tag deve essere `v` + la versione di `package.json` e `Cargo.toml`, altrimenti il workflow si ferma subito. Le note
  mostrate nell'app sono il messaggio del tag annotato (`git tag -a v0.2.0 -m "…"`) oppure, se manca, le note che
  GitHub genera dalle modifiche; il testo della pagina della release (istruzioni di installazione) non finisce
  nell'app. Le build locali (`npm run tauri build`) non creano
  pacchetti di aggiornamento e non richiedono la chiave privata: `createUpdaterArtifacts` è attivo solo in
  `src-tauri/tauri.release.conf.json`.

## Telegram

FlussoMCP non usa un bot condiviso: ne crei uno tuo, e solo la tua copia dell'app ne conosce il token.

**Creare il bot**

1. In Telegram apri la chat con **@BotFather** (quello con la spunta di verifica) e invia `/newbot`.
2. Scegli un nome e uno username che finisca per `bot`. BotFather risponde con il **token**.
3. In FlussoMCP incolla il token nella configurazione di Telegram. L'app controlla che il bot risponda, salva il
   token cifrato e non lo mostra più.
4. Collega te stesso come approvatore: l'app genera un codice monouso (8 caratteri, valido 10 minuti) da inviare
   al bot, anche con un link. Si possono collegare al massimo 5 approvatori.

**Nell'app** tutto sta nella pagina **Telegram** (`Ctrl/⌘+0`), in tre schede. *Approvazioni*:
approvatori (aggiungi con QR o codice, rimuovi), quanto mostrare nei messaggi con un esempio dal vivo. *Chat per
l'IA*: le chat nuove da autorizzare o bloccare, quelle autorizzate con i loro tag, i messaggi salvati (che puoi
leggere e cancellare) e i giorni di conservazione. *Bot*: interruttore generale («Bot attivo»), stato del collegamento, messaggio di prova,
sostituzione del token, scollegamento. Se il bot smette di funzionare (token revocato, bot usato da un altro programma, rete
assente) la pagina lo dice in alto e la voce di menu mostra un pallino rosso.

**Approvazioni dal telefono**: per ogni azione in attesa il bot manda un messaggio con «Approva» e «Rifiuta» (al più
tre messaggi al minuto: quando le azioni sono di più arrivano insieme, in un elenco). Di un'email il messaggio
mostra tutti i destinatari (A, Cc, Ccn); se sono troppi per starci, da Telegram si può solo rifiutare. I pulsanti valgono una volta sola, solo per l'approvatore che li ha ricevuti e solo
finché l'azione è in attesa; chi non è collegato non ottiene risposta. Comandi: `/pending`, `/status`, `/pause`,
`/resume`, `/help`. Ogni decisione presa da Telegram compare nel registro delle attività con il nome di chi l'ha
presa.

**L'IA e le chat**: una chat (privata, gruppo o canale) in cui il bot riceve messaggi compare nell'app come «in
attesa» e resta invisibile all'IA finché non la consenti. Una chiave API vede le chat solo se glielo permetti, con
lettura e invio separati. `telegram_send_message` è sempre un'azione da approvare. Nei gruppi, con la *privacy mode*
predefinita di BotFather, il bot riceve solo i comandi e le risposte dirette a lui.

**Privacy**

- Le chat con un bot **non sono cifrate end-to-end**: tutto ciò che il bot invia o riceve passa dai server di
  Telegram. Con il livello di dettaglio dei messaggi di approvazione scegli quanto mostrare (minimo, riepilogo,
  anteprima): con «anteprima» parti di email e file escono dal tuo computer.
- I messaggi delle chat consentite sono conservati nel database locale per il numero di giorni che imposti
  (30 per default) e poi cancellati; bloccare una chat cancella subito i suoi messaggi.
- Ciò che arriva da una chat è testo scritto da altri: l'IA lo riceve marcato come contenuto non attendibile, e
  qualunque azione ne derivi passa comunque dalla coda di approvazione.
- Il token sta solo nell'archivio cifrato dei segreti: non è nei log, non torna all'interfaccia e
  nell'esportazione entra solo se scegli una passphrase. Dopo un import o un ripristino il bot resta spento finché
  non hai ricontrollato approvatori e chat.

**Se il token è compromesso** (incollato per errore in una chat, in uno screenshot, in un repository): chi lo
possiede può leggere i messaggi diretti al bot e scrivere a suo nome, ma non può approvare azioni, perché i
pulsanti sono verificati dall'app. Fai così:

1. In @BotFather invia `/revoke`, scegli il bot e ottieni un token nuovo: quello vecchio smette subito di funzionare.
2. In FlussoMCP inserisci il token nuovo (lo stesso bot viene riconosciuto, approvatori e chat restano).
3. Controlla nel registro delle attività le decisioni prese da Telegram e, se hai dubbi, scollega e ricollega gli
   approvatori.

Se l'app segnala un **conflitto**, un altro programma sta usando lo stesso token (un'altra copia di FlussoMCP o un
webhook): un bot può avere un solo lettore alla volta.

## Come si connette un client MCP

Il server ascolta su `127.0.0.1:7411` per impostazione predefinita, endpoint `/mcp`. Ogni richiesta richiede
l'header `Authorization: Bearer flusso_…`, con una chiave creata nella sezione **Chiavi e connessione**.
L'app mostra gli snippet pronti per Claude Desktop, Claude Code, Cursor e per i client HTTP generici.

**HTTP diretto** (client che supportano MCP over Streamable HTTP):

```
URL:    http://127.0.0.1:7411/mcp
Header: Authorization: Bearer flusso_…
```

**stdio tramite `flusso-bridge`** (client che parlano solo stdio, come Claude Desktop). Il binario si ottiene con
`cargo build --release -p flusso-bridge` (in `target/release/`). Esempio per `claude_desktop_config.json`
(su Windows `%APPDATA%\Claude\`, su macOS `~/Library/Application Support/Claude/`):

```json
{
  "mcpServers": {
    "flusso": {
      "command": "C:\\percorso\\assoluto\\flusso-bridge.exe",
      "env": {
        "FLUSSO_URL": "http://127.0.0.1:7411/mcp",
        "FLUSSO_API_KEY": "flusso_…"
      }
    }
  }
}
```

Su Linux e macOS il percorso è senza `.exe`. Il ponte accetta anche `--url` e `--key`, ma preferisci le variabili
d'ambiente: gli argomenti sono visibili nella lista dei processi. Se FlussoMCP non è avviato o la chiave non è
valida, il client riceve un errore JSON-RPC che spiega cosa controllare; i log del ponte vanno solo su stderr.

## Modello di sicurezza

- **Nessuna esecuzione silenziosa**: ogni azione esecutiva è `in attesa`, approvata dall'utente, da una regola o da
  un'auto-approvazione esplicita, e registrata con chi l'ha decisa. Un'azione non può essere eseguita due volte.
- **Server locale per default**: il bind è su `127.0.0.1`; `0.0.0.0` solo se attivi l'accesso dalla LAN. Una
  richiesta con header `Origin` non locale viene rifiutata (difesa da DNS rebinding).
- **Chiavi API**: si salva solo l'hash SHA-256 e il prefisso; il confronto avviene in tempo costante. Chiavi revocate
  o scadute ricevono 401.
- **Segreti cifrati**: password e token sono cifrati con XChaCha20-Poly1305 in una tabella dedicata. La chiave
  master sta nel portachiavi di sistema (Credential Manager, Keychain, Secret Service) con ripiego su un file
  `master.key` con permessi 0600 nella cartella dati. Né il database né i backup contengono segreti in chiaro, e
  i segreti non finiscono nei log.
- **Telegram**: il token del bot sta solo nell'archivio dei segreti; decide solo chi è stato collegato con un
  codice monouso, con pulsanti monouso legati a un'azione e a un approvatore; le chat sono invisibili all'IA finché
  non le consenti, e inviare un messaggio richiede sempre l'approvazione.
- **Percorsi sicuri**: `..`, percorsi assoluti e link simbolici che escono dalla radice di una cartella vengono
  rifiutati; le cartelle in sola lettura bloccano le scritture anche a livello di backend.

## Compilare ed eseguire

**Prerequisiti** (Tauri 2, dettagli su <https://v2.tauri.app/start/prerequisites/>):

- Tutti: [Rust stable](https://rustup.rs) (almeno 1.95) e [Node.js LTS](https://nodejs.org).
- **Windows 11**: Microsoft C++ Build Tools (carico di lavoro "Sviluppo desktop con C++") e WebView2 (già
  presente su Windows 11).
- **macOS**: Xcode Command Line Tools (`xcode-select --install`).
- **Linux (Debian/Ubuntu)**:

  ```sh
  sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
    librsvg2-dev libssl-dev build-essential libxdo-dev patchelf
  ```

**Comandi:**

```sh
npm install            # dipendenze del frontend
npm run tauri dev      # sviluppo, con ricaricamento dell'interfaccia
npm run tauri build    # pacchetto installabile per il sistema in uso
```

Test e controlli:

```sh
npm run build              # typecheck TypeScript incluso, poi build Vite
npm run lint               # ESLint
npm run check:i18n         # stesse chiavi in italiano e inglese, in tutti i dizionari
cargo clippy --workspace --all-targets
cargo test --workspace     # store, segreti, export/import, motore di approvazione, server MCP, ponte

# JSON reale del backend (anche gli stati dell'aggiornamento) confrontato con src/lib/api/types.ts
FLUSSO_CONTRACT_DUMP=target/contract.json cargo test --workspace
npm run check:contract

# server MCP senza interfaccia (dati e cartella temporanei, stampa URL e chiave di prova)
cargo run -p flusso-engine --example headless
# ...oppure prova del ponte stdio contro quel server
cargo build -p flusso-bridge
cargo run -p flusso-engine --example headless -- --bridge target/debug/flusso-bridge   # .exe su Windows
```

Nel browser, senza il backend (`npm run dev`), l'interfaccia usa un mock in memoria con dati di esempio.
`npm run tauri dev` avvia Vite sulla porta 1420 (deve essere libera). Le variabili `FLUSSO_DATA_DIR` (cartella dei
dati) e `FLUSSO_VAULT_FILE_ONLY=1` (chiave master su file invece del portachiavi di sistema) servono per provare l'app
su dati usa e getta.

## Stato delle verifiche

I test automatici coprono lo store e le migrazioni, i segreti, export/import, il motore di approvazione, il server MCP
su database e cartelle temporanee, la sicurezza dei percorsi e il ponte `flusso-bridge` contro un server HTTP di
prova. L'integrazione con IMAP/SMTP, Nextcloud e Google Drive è coperta da test unitari sulla logica (parsing,
costruzione dei messaggi, percorsi) ma **non ancora verificata contro server reali**. Dell'aggiornamento automatico sono
testate la logica (stati, versione saltata, confronto delle versioni, rilevamento di deb/rpm) e l'interfaccia sul mock;
un'installazione vera si verifica solo con una release pubblicata. L'integrazione Telegram è testata con un client
finto e con un server HTTP locale (mappa degli errori, token mai presente in errori e log), **mai contro la vera
Bot API**: il primo collegamento con un bot reale è la verifica che manca. La compilazione è prevista su
Windows, Linux e macOS in CI.

## Struttura del repository

```
Cargo.toml                 workspace Rust
crates/flusso-core/        modelli, store SQLite, segreti, export/import/backup, trait dei backend, eventi
crates/flusso-mail/        backend email (IMAP + SMTP)
crates/flusso-files/       backend cartelle (locale, WebDAV, Google Drive) e OAuth Google
crates/flusso-engine/      catalogo strumenti, motore di approvazione, linee guida, server MCP HTTP
crates/flusso-bridge/      ponte stdio <-> HTTP per client solo-stdio
crates/flusso-telegram/    client della Bot API e servizio del bot (approvazioni, chat, messaggi)
src-tauri/                 app desktop: comandi Tauri, tray, notifiche, avvio del server
src/                       interfaccia React + TypeScript
assets/                    kit di brand (marchio, icone, font)
docs/DESIGN.md             specifica di progetto (contratto tra i componenti)
docs/CONTRACTS.md          interfacce tra i componenti
.github/workflows/ci.yml   CI su Windows, Linux e macOS
```

Dettagli di architettura e modello dati: [`docs/DESIGN.md`](docs/DESIGN.md).

## Licenza

Creato da Martini Multimedia s.a.s., autore Alain Martini. Distribuito con licenza MIT. Copyright (c) 2026 Alain Martini. Vedi [`LICENSE`](LICENSE).
