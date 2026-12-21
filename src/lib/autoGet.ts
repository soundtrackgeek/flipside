import { commands, events } from "../bindings";
import type {
  AlbumCard, ConnectionSnapshot, DiscoveryAlbum, SearchResult, TransferQueueSnapshot, UsenetTransferQueue,
} from "../bindings";
import { errorMessage, formatBytes, remoteFolder, remoteTitle, simplifyTitle } from "./format";

/* ------------------------------------------------------- Soulseek grouping */

const AUDIO = new Set(["flac", "mp3", "m4a", "aac", "ogg", "opus", "wav", "aiff", "ape", "wv"]);

export interface Candidate {
  id: string;
  username: string;
  folder: string;
  files: SearchResult[];
  formats: Set<string>;
  totalSize: number;
  slotFree: boolean;
  speed: number;
  queue: number;
}

/** Groups Soulseek search hits into one candidate per user folder, best first. */
export function group(results: Iterable<SearchResult>, limit = 30): Candidate[] {
  const map = new Map<string, Candidate>();
  for (const r of results) {
    const ext = r.extension.toLowerCase().replace(/^\./, "");
    if (r.isPrivate || !AUDIO.has(ext)) continue;
    const folder = remoteFolder(r.filename);
    const key = `${r.username.toLowerCase()}\u001f${folder.toLowerCase()}`;
    const c = map.get(key);
    if (c) {
      if (!c.files.some((f) => f.filename === r.filename)) { c.files.push(r); c.totalSize += r.sizeBytes; }
      c.slotFree ||= r.slotFree;
      c.speed = Math.max(c.speed, r.averageSpeed);
      c.queue = Math.min(c.queue, r.queueLength);
      c.formats.add(ext.toUpperCase());
    } else {
      map.set(key, { id: key, username: r.username, folder, files: [r], formats: new Set([ext.toUpperCase()]), totalSize: r.sizeBytes, slotFree: r.slotFree, speed: r.averageSpeed, queue: r.queueLength });
    }
  }
  return [...map.values()]
    .map((c) => ({ ...c, files: [...c.files].sort((a, b) => a.filename.localeCompare(b.filename, undefined, { numeric: true, sensitivity: "base" })) }))
    .sort((a, b) => Number(b.slotFree) - Number(a.slotFree) || b.files.length - a.files.length || b.speed - a.speed || a.queue - b.queue)
    .slice(0, limit);
}

/** Searches Soulseek until it finishes (or times out) and returns ranked complete releases. */
async function pickSoulseek(album: AlbumCard, stopped: () => boolean): Promise<Candidate[]> {
  const id = `flip-auto-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
  const found = new Map<string, SearchResult>();
  let finished = false;
  const off = await events.flipsideSoulseekSearch.listen((e) => {
    const p = e.payload;
    if (p.snapshot.clientId !== id) return;
    p.results.forEach((r) => found.set(r.id, r));
    if (p.event === "completed" || p.event === "stopped" || p.event === "error") finished = true;
  });
  const wanted = album.trackCount ?? 0;
  const good = () =>
    group(found.values(), Infinity).filter((c) =>
      wanted ? c.files.length >= Math.max(3, Math.round(wanted * 0.8)) && c.files.length <= wanted * 1.6 : c.files.length >= 3,
    );
  try {
    await commands.searchStart(id, `${album.artist} ${simplifyTitle(album.title)}`.trim());
    const started = Date.now();
    while (!stopped() && !finished && Date.now() - started < 22_000) {
      await new Promise((r) => setTimeout(r, 1000));
    }
  } finally {
    off();
    void commands.searchStop(id).catch(() => undefined);
    void commands.searchClose(id).catch(() => undefined);
  }
  const lossless = (c: Candidate) => (c.formats.has("FLAC") ? 1 : 0);
  return good().sort((a, b) => Number(b.slotFree) - Number(a.slotFree) || lossless(b) - lossless(a) || b.speed - a.speed);
}

/* ---------------------------------------------------------------- Pipeline */

/** How many confident Usenet matches Auto-get inspects before giving up on Usenet. */
const USENET_CANDIDATES = 40;

export type StepId = "deemix" | "usenet" | "soulseek";

const STEP_LABEL: Record<StepId, string> = { deemix: "Tidal", usenet: "Usenet", soulseek: "Soulseek" };
export type StepState = "pending" | "running" | "done" | "skipped" | "failed";

export interface AutoDeps {
  startDeemix: (album: AlbumCard, allowDuplicate?: boolean) => Promise<{ ok: boolean; message: string }>;
  setUsenet: (queue: UsenetTransferQueue) => void;
  setSoulseek: (queue: TransferQueueSnapshot) => void;
  /** Read when the Soulseek step starts, so a long batch sees the current connection. */
  connection: () => ConnectionSnapshot | null;
  stopped?: () => boolean;
}

export interface AutoOutcome {
  /** Where the album came from; "owned" when it was already downloaded, null when nothing worked. */
  via: StepId | "owned" | null;
  message: string;
}

/** A card for an album the catalog doesn't have, so the providers can still look for it by name. */
export function discoveryCard(album: DiscoveryAlbum): AlbumCard {
  return {
    id: "", title: album.title, artist: album.artist, artistId: null, cover: album.cover, coverLarge: album.cover,
    year: album.year, releaseDate: null, kind: "album", trackCount: null, explicit: false, deezerId: null,
  };
}

/** Finds the catalog (Apple Music) copy of a MusicBrainz album, or falls back to a plain card. */
export async function resolveDiscovery(album: DiscoveryAlbum): Promise<AlbumCard> {
  return (await commands.catalogResolveAlbum(album.artist, album.title)) ?? discoveryCard(album);
}

/** The album's Tidal id: null when Tidal doesn't have it, undefined when Tidal can't be searched. */
export async function findDeezerId(album: AlbumCard): Promise<string | null | undefined> {
  try {
    return await commands.catalogDeezerAlbumId(album.artist, album.title);
  } catch {
    return undefined;
  }
}

type Reporter = (id: StepId, state: StepState, detail: string) => void;
type Run = { key: string; title: string; detail: string; stopped: boolean; stop: () => void };
let runs: Run[] = [];
const subscribers = new Set<() => void>();
export const activeRuns = () => runs;
export function subscribeRuns(fn: () => void) {
  subscribers.add(fn);
  return () => { subscribers.delete(fn); };
}
function publish(next: Run[]) {
  runs = next;
  subscribers.forEach(fn => fn());
}

const stoppedOutcome: AutoOutcome = { via: null, message: "Auto-get stopped. No further sources will be tried." };

// A run belongs to the app, not to the drawer. Closing or reopening it must not
// submit a second copy or lose the next candidate after a late transfer failure.
export async function autoGet(
  album: AlbumCard, deps: AutoDeps, report: Reporter = () => undefined, only: StepId | null = null,
): Promise<AutoOutcome> {
  const key = JSON.stringify([album.artist.trim().toLowerCase(), album.title.trim().toLowerCase(), album.year]);
  if (runs.some(r => r.key === key)) return { via: null, message: "Already running. Follow this album in Downloads." };
  let cancelled = false;
  const update = (patch: Partial<Run>) => publish(runs.map(r => r.key === key ? { ...r, ...patch } : r));
  publish([...runs, { key, title: `${album.artist} — ${album.title}`, detail: "Starting…", stopped: false,
    stop: () => { cancelled = true; update({ stopped: true }); } }]);
  const stopped = () => cancelled || !!deps.stopped?.();
  try {
    const result = await runProviders(album, deps, (id, state, detail) => {
      if (state === "running") update({ detail: `${STEP_LABEL[id]} · ${detail}` });
      report(id, state, detail);
    }, only, stopped);
    return stopped() && !result.via ? stoppedOutcome : result;
  } catch (error) {
    return { via: null, message: errorMessage(error) };
  } finally {
    publish(runs.filter(r => r.key !== key));
  }
}

type Result = "completed" | "failed" | "removed";
const delay = () => new Promise<void>(resolve => setTimeout(resolve, 1500));

// Only a terminal failure authorizes another transfer. A missing row may be
// a manual cancellation or a cleared completion. Neither should be retried.
async function watch<T>(initial: T, snapshot: () => Promise<T>, status: (queue: T) => Result | null,
    stopped: () => boolean): Promise<Result> {
  let queue = initial;
  let failures = 0;
  while (true) {
    const result = status(queue);
    if (result) return result;
    if (stopped()) return "removed";
    await delay();
    try {
      queue = await snapshot();
      failures = 0;
    } catch (error) {
      // A snapshot error is not a transfer failure. Keep watching without
      // starting a competing download on another source.
      if (++failures >= 4) throw error;
    }
  }
}

async function runProviders(album: AlbumCard, deps: AutoDeps, onStep: Reporter,
    only: StepId | null, stopped: () => boolean): Promise<AutoOutcome> {
  const excluded = (id: StepId) => {
    if (!only || only === id) return false;
    onStep(id, "skipped", `Skipped: ${STEP_LABEL[only]} only`);
    return true;
  };

  // 1. Tidal
  if (!excluded("deemix")) try {
    onStep("deemix", "running", "Checking your Tidal account...");
    const cred = await commands.getDeemixCredentialStatus();
    // The card's id is Apple Music's; Tidal needs its own id.
    const deezerId = !cred.configured ? null : album.deezerId ?? await findDeezerId(album);
    if (!cred.configured) {
      onStep("deemix", "skipped", "Sign in to Tidal in Settings");
    } else if (deezerId === undefined) {
      onStep("deemix", "skipped", "Tidal search is unavailable");
    } else if (!deezerId) {
      onStep("deemix", "skipped", "Not available on Tidal");
    } else {
      album = { ...album, deezerId };
      const pre = await commands.preflightDeemixAlbumDownload({ albumId: deezerId, artist: album.artist, album: album.title, year: album.year });
      if (pre.alreadyDownloaded) {
        onStep("deemix", "done", "Already in your Tidal folder");
        return { via: "owned", message: "You already have this album, so nothing to do. Use the Tidal tab to download another copy." };
      }
      onStep("deemix", "running", "Downloading from Tidal...");
      if (stopped()) return stoppedOutcome;
      const result = await deps.startDeemix(album);
      if (result.ok) {
        onStep("deemix", "done", result.message);
        return { via: "deemix", message: "Got it from Tidal." };
      }
      onStep("deemix", "failed", result.message);
    }
  } catch (e) {
    onStep("deemix", "failed", errorMessage(e));
  }

  if (stopped()) return stoppedOutcome;
  // 2. Usenet
  if (!excluded("usenet")) try {
    onStep("usenet", "running", "Searching Usenet...");
    const res = await commands.usenetSearch({ title: album.title, artist: album.artist, year: album.year, limit: 40 });
    // Preserve the same edition, year and format ranking shown in Edge.
    const confident = res.results
      .filter((r) => r.matchScore >= 60);
    const tried = new Set<string>();
    let last = "";
    for (const candidate of confident.slice(0, USENET_CANDIDATES)) {
      if (stopped()) return stoppedOutcome;
      if (tried.has(candidate.guid)) continue;
      tried.add(candidate.guid);
      const label = `Attempt ${tried.size}: ${candidate.title}`;
      onStep("usenet", "running", `Checking ${label}`);
      let queue: UsenetTransferQueue;
      try {
        const check = await commands.usenetScreenRelease({ guid: candidate.guid, downloadUrl: candidate.downloadUrl });
        if (!check.ok) { last = "NZB failed screening"; continue; }
        if (stopped()) return stoppedOutcome;
        queue = await commands.usenetEnqueueDownload({
          guid: candidate.guid, title: candidate.title, indexer: candidate.indexer,
          downloadUrl: candidate.downloadUrl, sizeBytes: candidate.sizeBytes,
          expectedArtist: album.artist, expectedAlbum: album.title, expectedYear: album.year, releaseGroupId: null,
        });
      } catch (error) {
        last = errorMessage(error);
        if (/already queued/i.test(last)) return { via: null, message: last };
        continue;
      }
      deps.setUsenet(queue);
      const transfer = [...queue.transfers].reverse().find(t => t.guid === candidate.guid);
      if (!transfer) return stoppedOutcome;
      let previous = "";
      const result = await watch(queue, commands.usenetTransfersSnapshot, q => {
        const t = q.transfers.find(t => t.id === transfer.id);
        if (!t) return "removed";
        if (t.status === "failed") { last = t.error || t.message; return "failed"; }
        if (t.status === "completed") return "completed";
        const detail = `${label} · ${t.status} ${Math.round(t.progressPercent)}%`;
        if (detail !== previous) onStep("usenet", "running", detail);
        previous = detail;
        return null;
      }, stopped).catch(() => "unknown" as const);
      if (result === "unknown") return { via: null, message: "Lost contact with Downloads. Check the transfer before retrying." };
      if (result === "removed") return stoppedOutcome;
      if (result === "completed") {
        onStep("usenet", "done", `Downloaded ${candidate.title} (${formatBytes(candidate.sizeBytes)})`);
        return { via: "usenet", message: "Downloaded on Usenet." };
      }
    }
    onStep("usenet", tried.size ? "failed" : "skipped", tried.size
      ? `Tried ${tried.size} releases. ${last}` : "No confident match");
  } catch (e) {
    onStep("usenet", "failed", errorMessage(e));
  }

  if (stopped()) return stoppedOutcome;
  // 3. Soulseek
  const connection = deps.connection();
  if (!excluded("soulseek")) {
    if (connection?.state !== "online") {
      onStep("soulseek", "skipped", `Soulseek is ${connection?.state ?? "offline"}`);
    } else try {
      onStep("soulseek", "running", "Listening for complete folders…");
      const candidates = await pickSoulseek(album, stopped);
      let last = "";
      for (const [index, c] of candidates.entries()) {
        if (stopped()) return stoppedOutcome;
        const label = `Source ${index + 1} of ${candidates.length} · ${c.username}`;
        onStep("soulseek", "running", label);
        let queue: TransferQueueSnapshot;
        try {
          queue = await commands.transferEnqueueRelease({
            title: `${album.artist} - ${album.title}${album.year ? ` (${album.year})` : ""}`,
            username: c.username, remoteFolder: c.folder,
            files: c.files.map(f => ({ title: remoteTitle(f.filename), remoteFilename: f.filename, sizeBytes: f.sizeBytes })),
            expectedTrackCount: c.files.length, releaseGroupId: null, alternatives: [],
          });
        } catch (error) {
          last = errorMessage(error);
          if (/already queued|already downloading|already in the release queue/i.test(last)) return { via: null, message: last };
          continue;
        }
        deps.setSoulseek(queue);
        const release = [...queue.transfers].reverse().find(t =>
          t.username === c.username && t.remoteFilename === c.files[0].filename)?.releaseId;
        if (!release) return stoppedOutcome;
        let previous = "";
        const result = await watch(queue, commands.transfersSnapshot, q => {
          const files = q.transfers.filter(t => t.releaseId === release);
          if (files.length !== c.files.length) return "removed";
          const failed = files.find(t => t.status === "failed");
          const done = files.filter(t => t.status === "completed").length;
          if (done === files.length) return "completed";
          if (failed && files.every(t => t.status === "completed" || t.status === "failed")) {
            last = failed.error || "Incomplete transfer";
            return "failed";
          }
          const detail = `${label} · ${done}/${files.length} files${files.some(t => t.status === "paused") ? " · Paused" : ""}`;
          if (previous !== detail) onStep("soulseek", "running", detail);
          previous = detail;
          return null;
        }, stopped).catch(() => "unknown" as const);
        if (result === "unknown") return { via: null, message: "Lost contact with Downloads. Check the transfer before retrying." };
        if (result === "removed") return stoppedOutcome;
        if (result === "completed") {
          onStep("soulseek", "done", `Downloaded ${c.files.length} tracks from ${c.username}`);
          return { via: "soulseek", message: "Downloaded on Soulseek." };
        }
      }
      if (stopped()) return stoppedOutcome;
      onStep("soulseek", candidates.length ? "failed" : "skipped", last || "No complete copy found");
    } catch (e) {
      onStep("soulseek", "failed", errorMessage(e));
    }
  }
  return only
    ? { via: null, message: `${STEP_LABEL[only]} could not get this album. Try its tab to pick a release by hand, or run Auto-get with every provider.` }
    : { via: null, message: "None of the providers could get this album. Try the individual tabs to pick a source by hand." };
}
