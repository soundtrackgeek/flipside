import { useEffect, useState } from "react";
import { Download, Play } from "lucide-react";
import { commands } from "../bindings";
import type { DiscoveryAlbum, HomeFeed } from "../bindings";
import { useApp } from "../store";
import { AlbumTile, ArtistTile, Section, SkeletonGrid, Empty } from "../components/ui";
import { DiscTile, useAlbumOpener, useArtistOpener } from "../components/DiscTile";
import { errorMessage, kindLabel } from "../lib/format";

let cached: HomeFeed | null = null;
let cachedNew: DiscoveryAlbum[] | null = null;

/** Apple storefront code -> what the chart hints say. */
function storeName(country: string): string {
  try {
    return new Intl.DisplayNames(["en"], { type: "region" }).of(country.toUpperCase()) ?? country.toUpperCase();
  } catch {
    return country.toUpperCase();
  }
}

/**
 * "New from your artists": studio albums from this year and last by artists you already own, that you
 * don't have yet. It comes from the For you index (MusicBrainz data in your databases), so it is instant
 * and personal, and it stays empty until that index has loaded.
 */
function NewFromYourArtists() {
  const [albums, setAlbums] = useState<DiscoveryAlbum[] | null>(cachedNew);
  const { open, resolving, drawerNode } = useAlbumOpener();
  const openArtist = useArtistOpener();

  useEffect(() => {
    let alive = true;
    let timer = 0;
    // Right after launch the index is still being built from your library (several seconds),
    // so an empty answer is retried for a little while.
    const load = (attempt: number) => {
      commands
        .discoveryQuery({ source: "missing", yearFrom: new Date().getFullYear() - 1, sort: "newest", offset: 0, limit: 30 })
        .then((page) => {
          if (!alive) return;
          if (page.items.length === 0 && attempt < 8) { timer = window.setTimeout(() => load(attempt + 1), 3000); return; }
          cachedNew = page.items;
          setAlbums(page.items);
        })
        .catch(() => alive && setAlbums([]));
    };
    load(0);
    return () => { alive = false; window.clearTimeout(timer); };
  }, []);

  if (!albums || albums.length === 0) return null;
  return (
    <Section title="New from your artists" hint="Studio albums from this year and last that you don't have yet">
      <div className="rail">
        {albums.map((a) => (
          <DiscTile key={a.id} album={a} busy={resolving === a.id} onOpen={(x, auto) => void open(x, auto)} onArtist={(n) => void openArtist(n)} />
        ))}
      </div>
      {drawerNode}
    </Section>
  );
}

export default function Home() {
  const { go } = useApp();
  const [feed, setFeed] = useState<HomeFeed | null>(cached);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    commands
      .catalogHome()
      .then((f) => { cached = f; if (alive) setFeed(f); })
      .catch((e) => alive && setError(errorMessage(e)));
    return () => { alive = false; };
  }, []);

  if (error && !feed) return <Empty>Couldn't load the store: {error}</Empty>;
  if (!feed) {
    return (
      <>
        <div className="skeleton" style={{ height: 300, borderRadius: 22, marginTop: 4 }} />
        <Section title="Top albums right now"><SkeletonGrid rail count={8} /></Section>
      </>
    );
  }

  const featured = feed.chartAlbums[0];
  const store = `Apple Music · ${storeName(feed.country)}`;

  return (
    <>
      {featured ? (
        <div className="hero">
          <div className="hero-bg" style={{ backgroundImage: `url(${featured.coverLarge})` }} />
          <div className="hero-body">
            <img className="hero-cover" src={featured.coverLarge} alt="" draggable={false} />
            <div className="hero-text">
              <div className="eyebrow">Most played {kindLabel(featured.kind).toLowerCase()}</div>
              <h1>{featured.title}</h1>
              <p>{featured.artist}{featured.year ? ` · ${featured.year}` : ""}</p>
              <div className="hero-actions">
                <button className="btn primary" onClick={() => go({ name: "album", id: featured.id, get: true })}>
                  <Download size={16} /> Get album
                </button>
                <button className="btn" onClick={() => go({ name: "album", id: featured.id })}>
                  <Play size={15} /> Open
                </button>
              </div>
            </div>
          </div>
        </div>
      ) : null}

      <NewFromYourArtists />

      <Section title="Top albums right now" hint={store}>
        <div className="grid">{feed.chartAlbums.slice(1, 19).map((a) => <AlbumTile key={a.id} album={a} />)}</div>
      </Section>

      {feed.genreShelves.map((shelf) => (
        <Section
          key={shelf.genre.id}
          title={`Top ${shelf.genre.name}`}
          hint={store}
          action={
            <button className="btn small ghost" onClick={() => go({ name: "genre", id: shelf.genre.id, title: shelf.genre.name })}>
              See all
            </button>
          }
        >
          <div className="rail">{shelf.albums.map((a) => <AlbumTile key={a.id} album={a} />)}</div>
        </Section>
      ))}

      <Section title="Browse by genre">
        <div className="genre-pills">
          {feed.genres.map((g) => (
            <button
              key={g.id}
              className="genre-pill"
              style={g.picture ? { ["--img" as string]: `url(${g.picture})` } : undefined}
              onClick={() => go({ name: "genre", id: g.id, title: g.name })}
            >
              <span>{g.name}</span>
            </button>
          ))}
        </div>
      </Section>

      {feed.topArtists.length > 0 ? (
        <Section title="Popular artists" hint="From the most-played songs">
          <div className="rail">{feed.topArtists.map((a) => <ArtistTile key={a.id} artist={a} />)}</div>
        </Section>
      ) : null}
    </>
  );
}
