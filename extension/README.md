# Flipside Connector

An Edge/Chrome (Manifest V3) extension that checks whether Flipside can get the album on the page you are
looking at and sends it to Flipside's Auto-get. Works on Discogs, Rate Your Music, Album Of The Year,
AllMusic and YouTube.

## Install (unpacked)

1. Open `edge://extensions`, turn on **Developer mode**, choose **Load unpacked**, and pick this `extension/` folder.
2. In Flipside open **Settings → Browser extension** and press **Copy** on the pairing token.
3. Click the extension's toolbar icon, paste the token, tick **Get albums automatically** if you want it,
   and press **Test connection**.

## How it works

- The page scraper (`sites.js`, `content.js`) finds the artist and album and shows a small Flipside pill.
- All traffic goes through the service worker (`background.js`) to `http://127.0.0.1:47615` (Flipside's local
  bridge). Flipside only accepts requests that carry the token and an extension `Origin`.
- `/check` reports Tidal (match + saved login), Usenet (best Prowlarr match) and whether Soulseek is online.
  `/get` makes Flipside open its Auto-get drawer for the album: Tidal, then Usenet, then Soulseek.
- The panel's **Auto / Usenet only / Soulseek only** switch picks where **Get it** may download from; it is sent
  to `/get` as `source` and remembered for the next page. With a single source the other providers are skipped,
  and **Get albums automatically** only fires when that source looks usable (a confident Usenet match, or
  Soulseek online).
- Detection is best effort. The panel's artist and album fields are editable before you press **Get it**.

## Tests

`cd extension/tests && npm install && npm test` runs the scraper tests against small HTML fixtures.

### Tidal audio quality

Reload the unpacked extension in Edge and refresh open music pages after updating Flipside. **Catalog** means a matching album was found. Choose **Verify lossless** to check track formats without downloading audio. **FLAC ✓** means every track returned a lossless manifest at check time. **AAC** identifies an album with at least one AAC track. Availability can change. Checking stops at the first non-lossless track or error.

### Edge album matching

The connector reads the **Released** year on Rate Your Music. Edit **Release year** or clear it to search across years. Flipside retains the requested title and year when fetching artwork. Auto-get checks matching Usenet releases in the order shown by the connector, preferring the requested edition and year before audio format and grab count. A failed NZB screening advances to the next candidate. While Flipside is open, Auto-get continues after transfer failures, including PAR2 failures, until one copy completes or the ranked candidates run out. Provider-only requests stay within that provider. **Stop retries** in Downloads leaves the current transfer alone. Paused transfers wait for resume. Cancelling a Soulseek release ends that run. Manual downloads remain single selections.
