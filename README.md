# Flipside

Current version: **0.24.2**

A beautiful, snappy **visual store for music** — browse charts and discographies like a record shop, then
grab what you want through **Tidal**, **Usenet (Prowlarr)** or **Soulseek**. Built with Rust, Tauri 2
and React.

## Features

- **Discover** — the most-played album, **New from your artists** (this year's and last year's studio albums by
  artists you own that you don't have yet), the Apple Music album chart, top Soundtrack / Electronic / Alternative /
  Rock albums, genre charts and popular artists. Charts follow the Apple Music store chosen in **Settings → Store**
  (United States by default).
- **For you** — studio albums you don't own: gaps in artists you collect, plus albums by similar artists you don't have
  yet (Last.fm → MusicBrainz/Discogs). Filter by decade (then a single year within it), year range, genre or text, and exclude genres (`scores` hides
  film/TV/game music, like in Music Library; e.g. `scores, Soundtrack, Synthwave`). Uses your Music Library databases
  (read-only) to hide everything you already own; only studio albums are listed (no live, compilations, EPs, singles).
- **Search** albums, artists and tracks; open rich album and artist pages (track lists, discographies, related
  artists, bios, tags, backdrops). The catalog is Apple Music (no account or key needed); artist discographies come
  from MusicBrainz and similar artists from Last.fm.
- **Auto-get** — one click: tries Tidal, then Usenet, then Soulseek, and stops at the first that delivers. It never
  takes a Tidal single in place of the album, and it checks a Usenet release's file list before queueing it.
- **Download all** — on an artist page, runs Auto-get on every studio album of that artist, one after another.
- **Choose source** — or pick a provider by hand in the drawer:
  - **Tidal** — album search and tagged FLAC or MP3 downloads.
  - **Usenet** — Prowlarr finds music NZBs (excluding Audio/Video and Audiobooks); Flipside downloads, repairs (PAR2) and extracts them itself. Video-only NZBs and fake releases
    (ones that contain a program such as an `.exe`, a password-protected archive, or no audio) are rejected and deleted.
  - **Soulseek** — a native protocol client with live results; downloads whole release folders.
- **Browser extension** — `extension/` holds an Edge/Chrome extension that, on Discogs, Rate Your Music, Album Of The
  Year, AllMusic and YouTube, shows whether the album on the page is available via Tidal, Usenet and Soulseek and
  sends it to Auto-get with one click (or automatically, if you enable it). A switch in its panel limits the
  download to **Usenet only** or **Soulseek only**. Load it unpacked from `edge://extensions`,
  then paste the token from **Settings → Browser extension**. See `extension/README.md`.
- **Pages remember where you were** — leave a page and come back (sidebar or Back) and its filters, loaded
  results and scroll position are as you left them, for the rest of the session.
- **Shared music** — in Settings, choose folders to share on Soulseek (many users only serve people who share).
- **Activity log** — what you search for and download (with the service, and the Soulseek user) is written as one
  JSON line per action to `%APPDATA%\com.soundtrackgeek.flipside\logs\activity.YYYY-MM-DD.jsonl`: events `search`,
  `download_queued` and `download`, each with `ts`, `id` and `service` (`catalog`, `deezer`, `usenet`, `soulseek`).
  It stays on this computer, is pruned after 90 days, and is what Watchme reads.
- **Downloads** page combining all three, with progress, pause/resume/cancel and *show in folder*.
- **Close to tray** — the window's X button hides Flipside to the system tray so downloads keep running
  (toggle in **Settings → Window**). Click the tray icon to reopen it; right-click it to **Quit**.
- **Auto-update** — checks GitHub on launch and every 30 minutes (or on demand in Settings); accept the update
  and it downloads, installs and restarts on its own.

## Install

Download the latest `Flipside_*_x64-setup.exe` from the
[Releases page](https://github.com/soundtrackgeek/flipside/releases/latest) and run it. After that, updates arrive
inside the app.

## First-time setup

Open **Settings** and fill in the providers you use. Secrets are stored in Windows Credential Manager.

| Provider | What you need |
| --- | --- |
| Store | Nothing to set up. Pick the Apple Music country for charts and search (default: United States). |
| Tidal | Browser sign-in and a download folder. |
| Usenet | Prowlarr URL + API key, and your Usenet provider's host, username and password. `unrar` and `par2` should be installed for extraction/repair. |
| Soulseek | Your Soulseek username and password. |
| Last.fm / Fanart.tv / Discogs | Optional API keys for bios, tags, artist backdrops and release details. |

### Seeding keys from `.env`

For development, copy `.env.example` to `.env` (it is gitignored) and fill it in. On startup, any provider keys
found there are copied into Credential Manager if they are not configured yet:

```
PROWLARR_API=
LAST_FM=
LAST_FM_SECRET=
DISCOGS_CONSUMER_KEY=
DISCOGS_CONSUMER_SECRET=
FANART_TV=
```

Run `./tools/setup-tidal.ps1` once with Python 3.12 or 3.13 and FFmpeg on PATH. Both apps share the helper environment, but each requires its own **Sign in to Tidal** in Settings. Approve the browser prompt and choose a download folder. The app stores its session in Windows Credential Manager. Sign out removes the local Tidal session. Old Tidal credentials are left untouched.

The unofficial tidalapi client requests lossless audio. For MP3 output, **AAC fallback** allows FFmpeg to convert high-quality AAC when Tidal supplies it instead of FLAC. This lossy conversion is reported in the download summary. Each new album folder also includes `tidal-receipt.json`. Match the saved file name to its `sourceFormat` (`flac` or `aac`) and `outputQuality` (`mp3_320`, `mp3_128` or `flac`). The receipt records the stream supplied by Tidal. Older downloads are left unchanged. Turn fallback off to require lossless input. FLAC output always requires lossless input. Encrypted tracks are unsupported. An unavailable track stops the album before it is published. Use only for music you have permission to save.

Default download folders are `Downloads\_Tidal`, `Downloads\_Usenet` and `Downloads\_SoulSeek`.

## Development

Requirements: Rust (stable), Node 22+, and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for
Windows (WebView2, MSVC build tools).

```bash
npm install
npm run tauri dev          # run the app with hot reload
npm run build              # type-check + build the frontend
npm run bindings           # regenerate src/bindings.ts from the Rust commands
cd src-tauri && cargo test --lib -- --test-threads=1
cd src-tauri && cargo test --lib -- --ignored   # live network smoke tests
```

Keyboard: `/` or `Ctrl+K` focuses search, `Alt+←` goes back, `Esc` closes the download drawer.

## Releases

Every push to `master` runs `.github/workflows/release.yml`, which builds the Windows installer, signs the update
artifacts and publishes a GitHub Release `v<version>` (installer, signature and `latest.json`). If that version
already has a release, the run does nothing — bump the version in `package.json`, `src-tauri/Cargo.toml` and
`src-tauri/tauri.conf.json` to ship a change (`npm run check:version` verifies they agree,
and that the "Current version" line above and the latest `CHANGELOG.md` entry match).

The updater needs the `TAURI_SIGNING_PRIVATE_KEY` repository secret; its public key lives in
`src-tauri/tauri.conf.json`.

## Credits

The Tidal, Usenet and Soulseek engines are ported from the author's *Music Library* app.

### Edge album matching

The connector reads the **Released** year on Rate Your Music. Edit **Release year** or clear it to search across years. Flipside retains the requested title and year when fetching artwork. Auto-get checks matching Usenet releases in the order shown by the connector, preferring the requested edition and year before audio format and grab count. A failed NZB screening advances to the next candidate. While Flipside is open, Auto-get continues after transfer failures, including PAR2 failures, until one copy completes or the ranked candidates run out. Provider-only requests stay within that provider. **Stop retries** in Downloads leaves the current transfer alone. Paused transfers wait for resume. Cancelling a Soulseek release ends that run. Manual downloads remain single selections.
