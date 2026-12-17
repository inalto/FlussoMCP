# FlussoMCP – asset grafici

Marchio: un'onda (il flusso delle azioni) che si chiude in una spunta (l'approvazione). I due punti sono le azioni in coda.

## Colori

| Nome | Hex | Uso |
|---|---|---|
| Petrolio | `#0B6E79` | colore principale, "MCP" nel logotipo, fondo icona app |
| Petrolio chiaro | `#4FC3CC` | marchio e "MCP" su fondo scuro |
| Ardesia | `#1C232E` | testo "Flusso", glifi tray su barra chiara |
| Ambra | `#F59E0B` | pallino "azioni in attesa" nella tray |

Font del logotipo: Space Grotesk Bold (negli SVG il testo è già convertito in tracciati, non serve il font installato).

## Cartelle

- `font/` – Space Grotesk (licenza SIL OFL 1.1, `OFL.txt`: uso libero anche commerciale, incorporabile nell'app)
  - `.ttf` 300/400/500/600/700 da installare sul PC o da incorporare nell'app
  - `web/` `.woff2` 400/500/700 (latin + latin-ext) per interfacce web/Tauri via `@font-face`

- `svg/` – **vettoriali**, da usare come sorgente
  - `mark.svg` marchio completo (punti + onda + spunta); `mark-dark-bg.svg`, `mark-white.svg`
  - `mark-mono.svg`, `mark-simple-mono.svg` usano `currentColor`: prendono il colore del testo dove li inserisci
  - `mark-simple.svg` versione senza punti, per dimensioni piccole
  - `wordmark.svg` / `wordmark-dark-bg.svg` logotipo orizzontale
  - `app-icon.svg` icona app (≥ 48 px), `app-icon-small.svg` (≤ 32 px)
- `pdf/` – vettoriali in PDF (per stampa, Affinity, Illustrator)
- `png/` – raster del marchio (256/512/1024) e del logotipo (altezza 160/320/640)
- `app-icon/`
  - `icon.ico` (Windows, 16–256 px), `icon.icns` (macOS), `icon.png` 512 (Linux)
  - `32x32.png`, `128x128.png`, `128x128@2x.png`: nomi già pronti per Tauri (`src-tauri/icons/`)
  - `icon-16 … icon-1024.png`: tutte le misure singole
- `tray/`
  - `windows/` `tray-light*` per barra chiara, `tray-dark*` per barra scura; `*-pending*` con pallino ambra; anche in `.ico` multi-misura
  - `macos/` `trayTemplate.png` + `@2x` (nero su trasparente: con `icon_as_template(true)` macOS lo colora da solo per tema chiaro/scuro); `trayPendingTemplate` con pallino
  - `linux/` PNG 22/24/48 chiari e scuri, più `tray-symbolic.svg`

Fino a 32 px il marchio usa la versione semplificata: i punti, a quella misura, diventerebbero rumore.
