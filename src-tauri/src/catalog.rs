//! The "store" side of Flipside: browsing and searching music metadata.
//!
//! Apple Music (`apple.rs`, no key needed) powers charts, search and album and artist pages;
//! artist discographies come from MusicBrainz (`meta.rs`). Last.fm, Fanart.tv and Discogs
//! enrich artist and album pages when their keys are configured. Responses are normalised
//! into small typed structs and cached in memory so navigation feels instant.
//!
//! Deezer's public API used to do all of this. It closes in January 2027; the only Deezer
//! call left is finding an album's Deezer id for the Deezer download step (`deezer.rs`).

use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::identity::{credit_keys, edition_title_key, loose_artist_key};
use crate::{apple, keys, library};

const CACHE_TTL: Duration = Duration::from_secs(600);

type Cache = HashMap<String, (Instant, Value)>;
static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

pub(crate) fn cached_get(url: &str, query: &[(&str, &str)]) -> Result<Value> {
    cached_get_with(url, query, || Ok(()))
}

/// Like `cached_get`, but runs `before_fetch` (a rate limiter) only when the network is used.
pub(crate) fn cached_get_with(
    url: &str,
    query: &[(&str, &str)],
    before_fetch: impl FnOnce() -> Result<()>,
) -> Result<Value> {
    let key = format!(
        "{url}?{}",
        query.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&")
    );
    if let Some((at, value)) = CACHE
        .lock()
        .ok()
        .and_then(|c| c.as_ref().and_then(|m| m.get(&key).cloned()))
    {
        if at.elapsed() < CACHE_TTL {
            return Ok(value);
        }
    }
    before_fetch()?;
    // MusicBrainz and Discogs reject anonymous clients: always identify ourselves.
    let mut request = crate::http::get(url)
        .timeout(Duration::from_secs(12))
        .set("User-Agent", crate::http::USER_AGENT);
    for (name, value) in query {
        request = request.query(name, value);
    }
    let value: Value = request
        .call()
        .map_err(|error| anyhow!("Request to {} failed: {error}", host(url)))?
        .into_json()
        .context("The provider returned an unreadable response")?;
    if let Ok(mut cache) = CACHE.lock() {
        let map = cache.get_or_insert_with(HashMap::new);
        if map.len() > 400 {
            map.clear();
        }
        map.insert(key, (Instant::now(), value.clone()));
    }
    Ok(value)
}

fn host(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AlbumCard {
    /// The catalog (Apple Music) id; empty for an album the catalog doesn't have.
    pub id: String,
    pub title: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub cover: String,
    pub cover_large: String,
    pub year: Option<i32>,
    pub release_date: Option<String>,
    pub kind: String,
    pub track_count: Option<u32>,
    pub explicit: bool,
    /// The Deezer album id, when already known. The Deezer download step looks it up otherwise.
    pub deezer_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ArtistCard {
    pub id: String,
    pub name: String,
    pub picture: String,
    pub fans: Option<u32>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TrackRow {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub duration_seconds: u32,
    pub disc: u32,
    pub position: u32,
    pub explicit: bool,
    pub album_id: Option<String>,
    pub album_title: Option<String>,
    pub cover: Option<String>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Genre {
    pub id: String,
    pub name: String,
    pub picture: String,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GenreShelf {
    pub genre: Genre,
    pub albums: Vec<AlbumCard>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HomeFeed {
    /// Apple storefront the charts come from ("us", "no", ...).
    pub country: String,
    pub chart_albums: Vec<AlbumCard>,
    pub top_artists: Vec<ArtistCard>,
    pub genres: Vec<Genre>,
    /// Top albums of a few genres, one rail each.
    pub genre_shelves: Vec<GenreShelf>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchResults {
    pub query: String,
    pub albums: Vec<AlbumCard>,
    pub artists: Vec<ArtistCard>,
    pub tracks: Vec<TrackRow>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AlbumDetail {
    pub album: AlbumCard,
    pub label: Option<String>,
    pub genres: Vec<String>,
    pub duration_seconds: u32,
    pub fans: Option<u32>,
    pub tracks: Vec<TrackRow>,
    pub upc: Option<String>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ArtistDetail {
    pub artist: ArtistCard,
    pub albums: Vec<AlbumCard>,
    pub related: Vec<ArtistCard>,
    pub top_tracks: Vec<TrackRow>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ArtistEnrichment {
    pub background: Option<String>,
    pub thumb: Option<String>,
    pub bio: Option<String>,
    /// "Wikipedia" or "Last.fm".
    pub bio_source: Option<String>,
    pub bio_url: Option<String>,
    pub tags: Vec<String>,
    pub similar: Vec<String>,
    pub listeners: Option<f64>,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AlbumEnrichment {
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub listeners: Option<f64>,
    pub label: Option<String>,
    pub styles: Vec<String>,
    pub country: Option<String>,
    pub discogs_url: Option<String>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn text(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// Lists never show albums you already own (when "hide owned" is on).
fn visible(albums: Vec<AlbumCard>) -> Vec<AlbumCard> {
    albums.into_iter().filter(|a| !library::should_hide(&a.artist, &a.title)).collect()
}

fn visible_tracks(tracks: Vec<TrackRow>) -> Vec<TrackRow> {
    tracks
        .into_iter()
        .filter(|t| t.album_title.as_deref().is_none_or(|album| !library::should_hide(&t.artist, album)))
        .collect()
}

fn clean_id(id: &str) -> Result<&str> {
    if !id.is_empty() && id.len() < 24 && id.bytes().all(|b| b.is_ascii_digit()) {
        Ok(id)
    } else {
        Err(anyhow!("Invalid id"))
    }
}

/// Whether a catalog credit ("Tim Atack & Jeremy Birchall") is the artist we want ("Tim Atack").
fn artist_matches(found: &str, wanted: &str) -> bool {
    let wanted_key = loose_artist_key(wanted);
    loose_artist_key(found) == wanted_key
        || credit_keys(found).first().is_some_and(|lead| *lead == wanted_key || loose_artist_key(lead) == wanted_key)
}

// ---------------------------------------------------------------------------
// Catalog queries (Apple Music)
// ---------------------------------------------------------------------------

type Joined<T> = std::thread::Result<Result<T>>;

fn joined<T>(result: Joined<T>, what: &str) -> Result<T> {
    result.map_err(|_| anyhow!("{what} task failed"))?
}

/// Genres shown as their own rail on Discover (Soundtrack, Electronic, Alternative, Rock).
const HOME_SHELVES: [&str; 4] = ["16", "7", "20", "21"];

pub fn home() -> Result<HomeFeed> {
    // Independent feeds load side by side so the first screen is quick.
    let (chart, artists, shelves) = std::thread::scope(|scope| {
        let chart = scope.spawn(|| apple::chart_albums(60));
        let artists = scope.spawn(|| apple::chart_artists(16));
        let shelves: Vec<_> = HOME_SHELVES
            .iter()
            .map(|id| (*id, scope.spawn(move || apple::genre_chart(id, 40))))
            .collect();
        let shelves: Vec<_> = shelves.into_iter().map(|(id, task)| (id, task.join())).collect();
        (chart.join(), artists.join(), shelves)
    });
    let chart_albums = visible(joined(chart, "chart")?);
    let genres = apple::genres();
    let genre_shelves = shelves
        .into_iter()
        .filter_map(|(id, result)| {
            let albums = visible(joined(result, "genre chart").ok()?);
            let genre = genres.iter().find(|g| g.id == id)?.clone();
            (!albums.is_empty()).then_some(GenreShelf { genre, albums })
        })
        .collect();
    Ok(HomeFeed {
        country: apple::country(),
        chart_albums,
        top_artists: joined(artists, "chart artists").unwrap_or_default(),
        genres,
        genre_shelves,
    })
}

pub fn genre_albums(id: &str) -> Result<Vec<AlbumCard>> {
    let id = clean_id(id)?;
    Ok(visible(apple::genre_chart(id, 100)?))
}

pub fn search(query: &str) -> Result<SearchResults> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(SearchResults { query: String::new(), albums: vec![], artists: vec![], tracks: vec![] });
    }
    let (albums, artists, tracks) = std::thread::scope(|scope| {
        let albums = scope.spawn(|| apple::search_albums(query, 48));
        let artists = scope.spawn(|| apple::search_artists(query, 12));
        let tracks = scope.spawn(|| apple::search_tracks(query, 12));
        (albums.join(), artists.join(), tracks.join())
    });
    Ok(SearchResults {
        query: query.to_owned(),
        albums: visible(joined(albums, "album search")?),
        artists: joined(artists, "artist search").unwrap_or_default(),
        tracks: visible_tracks(joined(tracks, "track search").unwrap_or_default()),
    })
}

pub fn album(id: &str) -> Result<AlbumDetail> {
    let id = clean_id(id)?;
    let found = apple::album(id)?;
    let mut tracks = found.tracks;
    for (index, track) in tracks.iter_mut().enumerate() {
        if track.position == 0 {
            track.position = (index + 1) as u32;
        }
        track.album_id = Some(found.album.id.clone());
    }
    Ok(AlbumDetail {
        label: found.label,
        genres: found.genre.into_iter().collect(),
        duration_seconds: tracks.iter().map(|t| t.duration_seconds).sum(),
        fans: None,
        upc: None,
        album: found.album,
        tracks,
    })
}

/// An artist and the releases Apple lists for them (newest first). The page shows MusicBrainz's
/// studio albums first and only falls back to these; similar artists come from Last.fm.
pub fn artist(id: &str) -> Result<ArtistDetail> {
    let id = clean_id(id)?;
    let (artist, albums) = apple::artist(id)?;
    Ok(ArtistDetail { artist, albums: visible(albums), related: vec![], top_tracks: vec![] })
}

/// The catalog artist with exactly this name (Apple ranks the best-known one first).
pub fn resolve_artist(name: &str) -> Result<Option<ArtistCard>> {
    let wanted = loose_artist_key(name);
    Ok(apple::search_artists(name, 10)?.into_iter().find(|a| loose_artist_key(&a.name) == wanted))
}

/// Finds the catalog album matching a MusicBrainz/Discogs release so it can be opened.
///
/// Albums often share their title with their lead single, so every title match is ranked rather
/// than taking the first one (see `best_album_match`). A miss opens the Get drawer instead, where
/// Usenet and Soulseek search by artist and title.
pub fn resolve_album(artist: &str, title: &str) -> Result<Option<AlbumCard>> {
    let wanted_title = edition_title_key(title);
    let found = apple::search_albums(&format!("{artist} {title}"), 25)?;
    Ok(best_album_match(
        found
            .into_iter()
            .filter(|a| artist_matches(&a.artist, artist) && edition_title_key(&a.title) == wanted_title),
    ))
}

/// Picks the most album-like card among title matches, or none when every match is a single.
pub(crate) fn best_album_match(cards: impl Iterator<Item = AlbumCard>) -> Option<AlbumCard> {
    fn rank(kind: &str) -> u8 {
        match kind.to_ascii_lowercase().as_str() {
            "album" => 3,
            "ep" | "compile" => 2,
            "" => 1,
            _ => 0,
        }
    }
    cards
        .filter(|a| !a.kind.eq_ignore_ascii_case("single"))
        // A genuine album can be one long track, so the track floor is only for EPs and untyped releases.
        .filter(|a| rank(&a.kind) == 3 || a.track_count.is_none_or(|n| n >= 3))
        .enumerate()
        // Ties keep the provider's order (earlier = more relevant), hence the reversed index.
        .max_by_key(|(index, a)| (rank(&a.kind), a.track_count.unwrap_or(0), std::cmp::Reverse(*index)))
        .map(|(_, a)| a)
}

// ---------------------------------------------------------------------------
// Enrichment (Last.fm, Fanart.tv, Discogs) — all optional
// ---------------------------------------------------------------------------

const LASTFM: &str = "https://ws.audioscrobbler.com/2.0/";

fn strip_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for c in input.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&quot;", "\"").replace("&amp;", "&").replace("&#39;", "'").trim().to_owned()
}

pub(crate) fn lastfm_json(method: &str, params: &[(&str, &str)]) -> Option<Value> {
    lastfm(method, params)
}

fn lastfm(method: &str, params: &[(&str, &str)]) -> Option<Value> {
    let key = keys::get("lastfm_key")?;
    let mut query = vec![
        ("method", method),
        ("api_key", key.as_str()),
        ("format", "json"),
        ("autocorrect", "1"),
    ];
    query.extend_from_slice(params);
    let value = cached_get(LASTFM, &query).ok()?;
    if value.get("error").is_some() {
        None
    } else {
        Some(value)
    }
}

fn tag_names(v: Option<&Value>) -> Vec<String> {
    v.and_then(|t| t.get("tag"))
        .and_then(Value::as_array)
        .map(|t| t.iter().map(|x| text(x, "name")).filter(|s| !s.is_empty()).take(6).collect())
        .unwrap_or_default()
}

fn summary_of(node: Option<&Value>, key: &str) -> Option<String> {
    node.and_then(|n| n.get(key))
        .map(|b| text(b, "summary"))
        .map(|s| strip_html(s.split("<a href").next().unwrap_or(&s)))
        .filter(|s| !s.is_empty())
}

pub fn artist_enrichment(name: &str) -> Result<ArtistEnrichment> {
    let info = lastfm("artist.getInfo", &[("artist", name)]);
    let artist = info.as_ref().and_then(|i| i.get("artist"));
    let mbid = artist.map(|a| text(a, "mbid")).filter(|s| !s.is_empty());
    let (background, thumb) = match (keys::get("fanart_key"), mbid) {
        (Some(key), Some(mbid)) => {
            let url = format!("https://webservice.fanart.tv/v3/music/{mbid}");
            match cached_get(&url, &[("api_key", key.as_str())]) {
                Ok(v) => {
                    let first = |k: &str| {
                        v.get(k)
                            .and_then(Value::as_array)
                            .and_then(|a| a.first())
                            .map(|x| text(x, "url"))
                            .filter(|s| !s.is_empty())
                    };
                    (first("artistbackground"), first("artistthumb"))
                }
                Err(_) => (None, None),
            }
        }
        _ => (None, None),
    };
    // Wikipedia reads better and is longer; Last.fm's blurb is the fallback.
    let (bio, bio_source, bio_url) = match crate::meta::wikipedia_bio(name) {
        Some((text, url)) => (Some(text), Some("Wikipedia".to_owned()), Some(url)),
        None => match summary_of(artist, "bio") {
            Some(text) => {
                let slug = percent_encoding::utf8_percent_encode(name, percent_encoding::NON_ALPHANUMERIC).to_string();
                (Some(text), Some("Last.fm".to_owned()), Some(format!("https://www.last.fm/music/{slug}")))
            }
            None => (None, None, None),
        },
    };
    Ok(ArtistEnrichment {
        background,
        thumb,
        bio,
        bio_source,
        bio_url,
        tags: tag_names(artist.and_then(|a| a.get("tags"))),
        similar: artist
            .and_then(|a| a.get("similar"))
            .and_then(|s| s.get("artist"))
            .and_then(Value::as_array)
            .map(|s| s.iter().map(|x| text(x, "name")).filter(|s| !s.is_empty()).collect())
            .unwrap_or_default(),
        listeners: artist
            .and_then(|a| a.get("stats"))
            .and_then(|s| text(s, "listeners").parse().ok()),
    })
}

pub fn album_enrichment(artist: &str, title: &str) -> Result<AlbumEnrichment> {
    let info = lastfm("album.getInfo", &[("artist", artist), ("album", title)]);
    let album = info.as_ref().and_then(|i| i.get("album"));
    let mut out = AlbumEnrichment {
        summary: summary_of(album, "wiki"),
        tags: tag_names(album.and_then(|a| a.get("tags"))),
        listeners: album.and_then(|a| text(a, "listeners").parse().ok()),
        label: None,
        styles: vec![],
        country: None,
        discogs_url: None,
    };

    if let (Some(key), Some(secret)) = (keys::get("discogs_key"), keys::get("discogs_secret")) {
        let found = cached_get(
            "https://api.discogs.com/database/search",
            &[
                ("type", "master"),
                ("artist", artist),
                ("release_title", title),
                ("per_page", "1"),
                ("key", key.as_str()),
                ("secret", secret.as_str()),
            ],
        )
        .ok()
        .and_then(|v| v.get("results").and_then(Value::as_array).and_then(|a| a.first().cloned()));
        if let Some(hit) = found {
            let list = |k: &str| -> Vec<String> {
                hit.get(k)
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
                    .unwrap_or_default()
            };
            out.styles = list("style");
            out.label = list("label").into_iter().next();
            out.country = Some(text(&hit, "country")).filter(|s| !s.is_empty());
            out.discogs_url = Some(text(&hit, "uri"))
                .filter(|s| !s.is_empty())
                .map(|u| format!("https://www.discogs.com{u}"));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str, kind: &str, tracks: Option<u32>) -> AlbumCard {
        AlbumCard {
            id: id.into(), title: "Same Title".into(), artist: "Artist".into(), artist_id: None,
            cover: String::new(), cover_large: String::new(), year: None, release_date: None,
            kind: kind.into(), track_count: tracks, explicit: false, deezer_id: None,
        }
    }

    #[test]
    fn album_match_prefers_the_album_over_its_title_single() {
        let pick = |cards: Vec<AlbumCard>| best_album_match(cards.into_iter()).map(|a| a.id);
        // The single comes first in the results, but the album wins.
        assert_eq!(pick(vec![card("s", "single", Some(1)), card("a", "album", Some(11))]), Some("a".into()));
        // A deluxe album with more tracks beats the standard one; an EP loses to both.
        assert_eq!(
            pick(vec![card("ep", "ep", Some(5)), card("std", "album", Some(10)), card("dlx", "album", Some(16))]),
            Some("dlx".into())
        );
        // Equal candidates keep the provider's order.
        assert_eq!(pick(vec![card("1", "album", Some(10)), card("2", "album", Some(10))]), Some("1".into()));
        // Only singles or 1-2 track EPs: no match, so Auto-get moves on to Usenet/Soulseek.
        assert_eq!(pick(vec![card("s", "single", Some(1)), card("x", "ep", Some(2))]), None);
        // ...but a real one-track album is still an album.
        assert_eq!(pick(vec![card("s", "single", Some(1)), card("d", "album", Some(1))]), Some("d".into()));
    }

    #[test]
    fn collaborations_match_their_lead_artist() {
        assert!(artist_matches("Tim Atack & Jeremy Birchall", "Tim Atack"));
        assert!(artist_matches("The Beatles", "Beatles"));
        assert!(artist_matches("Radiohead", "radiohead"));
        assert!(!artist_matches("Jeremy Birchall & Tim Atack", "Tim Atack"));
        assert!(!artist_matches("Radiohead Tribute Band", "Radiohead"));
    }

    #[test]
    fn ids_must_be_numeric() {
        assert!(clean_id("302127").is_ok());
        assert!(clean_id("../etc").is_err());
        assert!(clean_id("").is_err());
    }

    #[test]
    fn html_is_stripped_from_bios() {
        assert_eq!(strip_html("A <b>band</b> &amp; friends"), "A band & friends");
    }

    // Live smoke tests against Apple Music: `cargo test --lib catalog -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_home_search_album_artist() {
        let home = home().expect("home feed");
        assert!(!home.chart_albums.is_empty(), "chart albums");
        assert!(!home.genres.is_empty(), "genres");
        println!(
            "country={} chart={} artists={} shelves={:?}",
            home.country,
            home.chart_albums.len(),
            home.top_artists.len(),
            home.genre_shelves.iter().map(|s| (s.genre.name.clone(), s.albums.len())).collect::<Vec<_>>()
        );

        let found = search("radiohead ok computer").expect("search");
        assert!(!found.albums.is_empty());
        let detail = album("1097861387").expect("album");
        assert_eq!(detail.album.title, "OK Computer");
        assert_eq!(detail.tracks.len(), 12);
        assert_eq!(detail.tracks[0].position, 1);
        let artist = artist("657515").expect("artist");
        assert!(!artist.albums.is_empty());
        println!("artist {} albums={}", artist.artist.name, artist.albums.len());

        let resolved = resolve_album("Radiohead", "OK Computer").expect("resolve").expect("found");
        assert_eq!(resolved.kind, "album");
        let collab = resolve_album("Tim Atack", "The Mother of All Cons (Music from the BBC Programme)").expect("resolve");
        println!("collab resolve: {:?}", collab.map(|a| (a.id, a.artist, a.title)));
        let who = resolve_artist("Hans Zimmer").expect("resolve artist").expect("found");
        assert_eq!(who.id, "454295032");
    }
}
