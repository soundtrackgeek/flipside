# Changelog

All notable changes to Flipside are documented here. Versions follow [Semantic Versioning](https://semver.org/).

## [0.24.2] - 2026-12-25

### Added

- Added a "Current version" line to the top of the README. `npm run check:version` now fails when that line or the latest CHANGELOG entry does not match the app version.

### Fixed

- Fixed `package-lock.json`, which still said 0.24.0, and made `npm run check:version` cover it.

## [0.24.1] - 2026-12-23

### Fixed

- **Obfuscated Usenet releases no longer overwrite their own tracks.** When multiple NZB files share the same filename (such as `abc.xyz.flac` across every track of an album), Flipside previously replaced the file on disk with each new download and left only the last track. Colliding files now keep unique names (preserving extensions), collided `.flac`/`.mp3` files in non-RAR releases are renamed from their embedded track tags, and downloads completed without PAR2 no longer claim to be verified.

## [0.24.0] - 2026-12-22

### Added

- Each new Tidal album includes `tidal-receipt.json` with the original FLAC or AAC source and output quality for each saved track.

## [0.23.0] - 2026-12-21

### Fixed

- Auto-get waits for transfer completion. A failed Usenet transfer, including PAR2 and extraction failures, advances to the next ranked release. Failed Soulseek folders advance to another peer. Downloads shows the current attempt and a Stop retries button.

## [0.22.0] - 2026-12-21

### Fixed

- Edge preserves the requested album and release year. Rate Your Music supplies the release date, and the year is editable. Tidal prefers the requested edition over extra tracks. Usenet prioritizes matching standard lossless and MP3 releases before deluxe reissues, with the same first choice in the badge and Auto-get.

## [0.21.0] - 2026-12-21

### Added

- Tidal can use high-quality AAC for individual MP3 tracks when lossless audio is unavailable. The existing fallback preference controls this. FLAC stays lossless.
- Auto shows the failed track and reason. The browser extension separates catalog matches from on-demand verification of all track formats.

## [0.20.0] - 2026-12-21

### Changed

- Replaced Deezer downloads with Tidal browser sign-in, album matching and tagged FLAC or MP3 output. Each app stores its own session. Existing folders and receipts are preserved. Requires the Tidal helper and FFmpeg.

## [0.19.0] - 2026-12-21

### Changed
- **The store now runs on Apple Music instead of Deezer.** Deezer is closing its public API in January 2027, and Discover, Search, genre pages and album and artist pages all depended on it. They now use Apple Music's charts and the iTunes Search API, which need no account or key. Album pages show Apple's track list, disc and track numbers, durations, genre and the label (read from the copyright line). Artist pages still list studio albums from MusicBrainz first and fall back to Apple's full albums; the artist photo comes from Fanart.tv when you have a key. Search calls are paced to Apple's limit of about 20 a minute, with short bursts allowed, and answers are cached for 10 minutes.
- **Discover has new shelves.** Editor's picks and New releases were Deezer features and are gone. In their place: **New from your artists** (this year's and last year's studio albums by artists you own that you don't have yet, from the For you index), the Apple Music album chart, top Soundtrack, Electronic, Alternative and Rock albums (each with **See all**), and Apple's genre charts, including Metal and Instrumental.
- **The Deezer download step finds the album on Deezer itself.** Album cards now carry the Apple Music id; Auto-get, the Get drawer's Deezer tab and the browser extension look up the Deezer id by artist and title when needed. Once Deezer's public API closes, the Deezer step reports "Deezer search is unavailable" and Auto-get moves on to Usenet and Soulseek.
- **Albums you own stay hidden when the store titles them differently.** Apple Music adds descriptors that libraries usually leave out, such as "Dune: Part Two (Original Motion Picture Soundtrack)", "Grand Theft Auto VI: Original Score", "Wicked (Original Broadway Cast Recording)" and "Unknown Pleasures (2019 Digital Master)". The owned-album check now also compares titles without soundtrack, score, cast-recording and digital-master descriptors, in both directions, so the albums in your library don't show up on Discover, in search or on genre pages. Live, demo and remix versions still count as different albums.
- **Discover no longer shows owned albums right after launch.** The store's first lists arrive in about a second, but loading your library takes several seconds, and lists built before it finished were not filtered at all. Store lists now wait for the first library load (up to 20 seconds) before hiding what you own, and **New from your artists** retries while its index is still being built.
- **Cover fallback uses Apple Music.** When the Cover Art Archive has no picture for a MusicBrainz album, Flipside tries Apple Music's artwork (then Discogs) instead of Deezer's.

### Added
- **Settings → Store** picks the Apple Music country for charts and search (United States by default; Norway, the United Kingdom, Sweden and others are listed).

## [0.18.0] - 2026-12-20

### Added
- **Pick the source in the browser extension.** The extension's panel has an **Auto · Usenet only · Soulseek only** switch above its buttons. Auto works as before (Deezer, then Usenet, then Soulseek); Usenet only and Soulseek only skip the other providers, so you can get an album from Usenet or Soulseek even when Deezer has it. The button reads **Get from Usenet** or **Get from Soulseek**, the choice is remembered between pages, and **Get albums automatically** follows it, firing only when the chosen source looks usable. The bridge's `/get` takes an optional `source` (`auto`, `usenet` or `soulseek`).

## [0.17.1] - 2026-12-13

### Fixed
- **Usenet no longer picks music videos or audiobooks over real albums.** Prowlarr searches previously queried the parent `3000` (Audio) category, which also returns `3020` (Audio/Video) and `3030` (Audio/Audiobook) releases — so a music video `.avi` with more grabs could outrank the actual MP3/FLAC album and then fail after downloading. Searches now request music subcategories only (`3010`, `3040`, `3050`, `3060`) and drop any `Audio/Video` or `Audio/Audiobook` rows returned by an indexer.
- **Pre-download NZB screening now catches video-only releases.** If a video-only NZB (such as `.avi`, `.mkv`, or `.mp4` with no audio or archive files) is ever mis-categorized as music, Flipside rejects it from its NZB file list before downloading, so Auto-get skips straight to the next candidate.
- **Usenet release year matching works on exact artist/album matches.** The +3 year match bonus was previously clamped away when all artist and album words matched; matching releases with the album's year now rank ahead of ones without it.

## [0.17.0] - 2026-11-23

### Added
- **Activity log.** Flipside now keeps a plain record of what you do in `logs\activity.YYYY-MM-DD.jsonl` in its data folder, one JSON line each: store searches, Soulseek searches from the Get drawer, Soulseek releases and Usenet NZBs you queue, and every finished download with its service (Deezer, Usenet or Soulseek) and, for Soulseek, the users who sent it. Auto-get's own provider searches are not logged; the album it gets is. Nothing is uploaded; files older than 90 days are deleted. Local tools such as Watchme read it.

## [0.16.0] - 2026-11-16

### Added
- **Fake Usenet releases are rejected.** Flipside now looks inside a release at three points and refuses it if it holds a program (`.exe`, `.scr`, `.bat`, `.msi`, `.lnk` and similar) or holds no audio at all: in the NZB's file list before anything is downloaded, in the RAR's file list before it is unpacked (an archive whose file list is password-protected is refused too), and in the unpacked files before they are moved into your Usenet folder. A rejected release is deleted from staging and its transfer fails with the reason.
- **Auto-get checks Usenet releases before queueing one.** It inspects up to four confident matches in order and queues the first that passes, so a fake at the top of the results no longer wins. The NZB it checked is reused for the download, so the indexer counts only one grab.

### Fixed
- **Auto-get and Download all no longer download a single in place of the album.** When an album shares its title with its lead single, Deezer often lists the single first, and Flipside took the first title match. It now prefers full albums, then the version with the most tracks, and never picks a single (or an EP of one or two tracks). If Deezer only has the single, Auto-get moves on to Usenet and Soulseek.

## [0.15.0] - 2026-11-15

### Added
- **Close to tray.** Flipside now has an icon in the system tray. With **Settings → Window → Close to tray** on (the default), the window's X button hides Flipside to the tray instead of quitting, so downloads and the browser extension keep working. Click the tray icon to bring the window back; right-click it for **Show Flipside** and **Quit**.

## [0.14.0] - 2026-11-14

### Added
- **For you** can filter by a single year. Pick a decade and a row of year chips (for example 1990 to 1999, each with its album count) appears under the decade chips; click one to show only that year, click it again to go back to the whole decade.

## [0.13.0] - 2026-11-08

### Added
- **Download all** button on artist pages (next to "Albums by …"). After a second click to confirm, it runs Auto-get (Deezer, then Usenet, then Soulseek) on every studio album in the list, one album at a time. A progress line shows which album it is on and has a **Stop** button; when it is done it sums up what came from where and lists the albums nobody had. The batch keeps running if you leave the page.

## [0.12.1] - 2026-11-08

### Fixed
- **For you** could show "Nothing to show yet" with every count at 0 after launch. The page asked for albums the moment your library finished loading, but the album list was still being built, so it got an empty answer and never asked again. It now waits (showing "Reading your library…") until the list is ready.

## [0.12.0] - 2026-11-08

### Added
- Every page remembers where you were. Go to another page and come back (sidebar or Back) and you get the same filters, the same loaded albums (including everything from **Show more**) and the same scroll position. On **For you** that means the source tab, decade, genre, years, text filter and sort are kept. It lasts until Flipside is closed.

### Changed
- **For you** keeps your place while **Find more** is running: the background refreshes now reload as many albums as you had loaded, instead of jumping back to the first 60.

## [0.11.1] - 2026-11-06

### Fixed
- **Find more** no longer stops by itself. When MusicBrainz (or another provider) throttled or failed for a moment, the whole run ended after a few quick errors, and the artists that failed were skipped until the next launch. It now waits out the outage, retries the round (up to 5 times, a minute apart) and only skips an artist when the next one succeeds. Stop still works at any time.

## [0.11.0] - 2026-11-06

### Added
- Browser extension ("Flipside Connector", in `extension/`) for Edge and Chrome. On Discogs, Rate Your Music, Album Of The Year, AllMusic and YouTube it shows a small Flipside pill with Deezer / Usenet / Soulseek availability for the album on the page, and a **Get it** button that starts Auto-get in Flipside. An opt-in setting starts Auto-get by itself when the album is found.
- Local bridge in the app (`127.0.0.1:47615`) that the extension talks to. Requests need a pairing token (**Settings → Browser extension**), a loopback `Host` and an extension `Origin`, so ordinary web pages cannot use it.

## [0.10.3] - 2026-11-06

### Fixed
- Artist pages no longer list singles and EPs. When MusicBrainz has no studio albums for an artist, the Deezer fallback now shows full albums only.

## [0.10.2] - 2026-11-06

### Changed
- For you status lines are clearer and cover both sides: "Albums missing from artists you own" (computed locally, no crawl), "Finding new artists: X / Y of your artists asked" and "Albums found for new artists: X / Y artists looked up". Hover each for an explanation.

## [0.10.1] - 2026-11-06

### Fixed
- For you kept saying "Reading your library…" with an empty list when opened right after launch, even after the library had finished loading (it asked once and never again). It now checks every two seconds until the library is ready and then fills in the albums.

## [0.10.0] - 2026-11-06

### Added
- For you: **progress counters**: "Your artists checked for similar artists: 23,200 / 42,000" and "Similar artists explored: X / Y", shown at all times and updated live.
- **Find more now keeps going**: it works through your artists round after round (Last.fm's rate limit is respected) until everything is checked, with a **Stop** button. Progress is saved, so stopping and starting again continues where it left off.

### Fixed
- Artists Last.fm had no similar artists for were asked about again on every pass; they are now marked as checked. Artists that fail are skipped for the rest of the session instead of being retried forever.

## [0.9.0] - 2026-11-05

### Added
- **Auto-get button on every album tile** (the wand, bottom-left on hover, next to the download button). One click starts Deezer → Usenet → Soulseek straight away, without opening the album first.

## [0.8.0] - 2026-11-05

### Added
- **Re-download** button on finished Deezer and Usenet rows in Downloads, for when you deleted an album and want it again. Usenet transfers now remember their original request (downloads made before this version cannot be repeated). Deezer re-runs skip the duplicate check.

## [0.7.0] - 2026-11-05

### Added
- **New artist page** in two sections:
  - **Albums by <artist>**: only that artist's own studio albums (from MusicBrainz, local data first), each with its original release year and cover. Falls back to Deezer's list only when MusicBrainz knows nothing about the artist.
  - **If you like <artist>…**: up to eight similar artists (Last.fm, or Deezer's related artists), each with a row of their own studio albums. Albums you already own stay hidden.
- **Wikipedia biography** on artist pages (checked to be about a musician), with a "Read more on Wikipedia" link; Last.fm's blurb is the fallback.
- **Original release year** on every album tile and on album pages. Deezer only knows the date of the release it serves (often a re-release, e.g. 2008 for a 1972 album) and gives search results no date at all, so the year now comes from MusicBrainz, looked up as tiles scroll into view and cached.

### Changed
- Clicking an artist name on a For you tile now opens that artist's page instead of running a search.
- "Best of", "Greatest Hits", anthology and similar titles are dropped from the studio-album lists, since MusicBrainz often leaves such records untagged.

## [0.6.0] - 2026-11-05

### Added
- Many more album covers on the For you page. When the Cover Art Archive has no picture (or times out), Flipside retries once and then looks the album up on **Deezer** and then **Discogs**. Answers, including "nothing found", are cached in the local database so each album is looked up once. In a 30-album sample the Cover Art Archive alone covered 19, Deezer and Discogs each found about half, and in the app 55 of the first 60 tiles now show art.

## [0.5.1] - 2026-11-05

### Fixed
- Excluded genres (and every other For you filter) were forgotten whenever the background crawl refreshed the page, so excluded albums reappeared a few seconds later. The refresh now always uses your current filters.

## [0.5.0] - 2026-11-05

### Added
- **Exclude genres** on the For you page: a tag field (type a genre and press Enter or comma) that hides any album with one of those genres, e.g. `scores`, `Soundtrack`, `Synthwave`. `scores` is Music Library's umbrella and expands to Action, Animation, Anime, Comedy, Documentary, Drama, Fantasy, Horror, Sci-Fi, Thriller, TV, Video Game and Western. Matching ignores case and hyphens, suggestions come from the genres on screen, and the list is remembered between sessions. Excluded genres also disappear from the genre chips and counts.

## [0.4.0] - 2026-11-05

### Added
- **For you** page: studio albums you don't own yet, with decade, year range, genre, text and sort filters.
  - *From artists you own*: gaps in your collection, computed from your Music Library database plus the MusicBrainz cache and the newer overlay (no network needed).
  - *From similar artists*: artists Last.fm says are similar to yours but that you don't have, with their albums found through MusicBrainz (Discogs as a fallback) by a background crawl that runs at launch when the data is a week old, or on "Find more". New albums appear as they are found.
  - **Studio albums only**: MusicBrainz primary type Album with no secondary types and at least one official release. Live albums, compilations, soundtracks, remixes, EPs, singles and bootlegs are excluded. Anything you own is excluded, as are releases marked "not in scope" in Music Library.
  - "Best match" sorting spreads results across artists instead of listing one prolific artist first.
  - Opening an album finds it on Deezer; if it isn't there, the Get drawer still offers Usenet and Soulseek.
- Settings → **Your library**: locations of the Music Library, MusicBrainz cache and overlay databases (auto-detected from Music Library by default), load status, and reload. All databases are opened read-only.
- **Hide albums I already own** (on by default): albums in your library no longer appear anywhere in Flipside (Discover, search, artist pages, genres).

### Fixed
- Discogs and MusicBrainz requests now identify Flipside with a proper User-Agent (Discogs refuses anonymous clients).
- Settings switch labels are left-aligned.

## [0.3.0] - 2026-11-05

### Added
- **Shared music** section in Settings (under Soulseek): add, enable/disable, remove and rescan shared folders, set upload slots, and see live upload activity. Many Soulseek users only serve people who share something back.

## [0.2.0] - 2026-11-05

### Added
- **Auto-get**: a one-click way to get an album. Flipside tries Deezer first, then Usenet (best Prowlarr match, at least a confident score), then Soulseek (best complete folder, preferring free slots and FLAC), and stops at the first provider that delivers. Each step shows its status and why it was skipped or failed.
- The album page now has "Auto-get" and "Choose source" buttons; the Get drawer opens on a new Auto tab, and the manual provider tabs are still there.

## [0.1.1] - 2026-11-05

### Fixed
- Pages could not be scrolled: the content area now scrolls, so the bottom of Discover (genres, charts) and Settings are reachable.

## [0.1.0] - 2026-11-05

### Added
- First release of Flipside, a Tauri 2 + Rust + React desktop app: a visual, snappy music store.
- Discover page with a featured album, Deezer editor's picks, genre browsing, the current album chart and popular artists.
- Search across albums, artists and tracks, plus album pages (track list, label, tags) and artist pages (discography filter, popular tracks, related artists, Fanart.tv backdrops, Last.fm bios).
- "Get this album" drawer with three download providers, ported from Music Library's Wish List:
  - **Deezer (Deemix)** — direct download with tagging, quality and folder-layout settings, and duplicate detection.
  - **Usenet** — Prowlarr search plus a built-in NZB downloader (NNTP, PAR2 repair, extraction).
  - **Soulseek** — native protocol client with live, streaming search results and release-folder downloads.
- Downloads page that merges all three providers with progress, pause/resume/cancel and "show in folder".
- Settings → Providers for Deezer ARL, Prowlarr/Usenet, Soulseek and the Last.fm, Fanart.tv and Discogs keys. Secrets are stored in Windows Credential Manager; keys in a local `.env` seed it on first run.
- Auto-update: checks GitHub releases on start and every 30 minutes, with a manual "Check for updates" button; accepting an update downloads and installs it automatically.
- GitHub Actions release workflow that builds the Windows installer (`.exe`) and publishes it, with the updater manifest, to Releases.
