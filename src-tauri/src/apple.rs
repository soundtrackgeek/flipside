//! Apple Music / iTunes: the store's catalog since Deezer closed its public API (January 2027).
//!
//! * The overall album and song charts come from Apple's RSS generator
//!   (`rss.marketingtools.apple.com`); genre charts from the older iTunes Store feeds
//!   (`itunes.apple.com/{country}/rss/topalbums/genre=…`).
//! * Search and album/artist pages use the iTunes Search API. It needs no key, but Apple asks
//!   for about 20 calls a minute, so those calls share a small token bucket: a few are
//!   instant, a long run of them (Download all, a busy extension) is paced.
//!
//! Everything is normalised into the catalog's own `AlbumCard` / `ArtistCard` / `TrackRow`.

use anyhow::{anyhow, Result};
use serde_json::Value;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::catalog::{cached_get, cached_get_with, AlbumCard, ArtistCard, Genre, TrackRow};

const SEARCH_API: &str = "https://itunes.apple.com";
const RSS_API: &str = "https://rss.marketingtools.apple.com/api/v2";

/// Genres offered on Discover, as Apple numbers them (verified against the iTunes feeds).
pub const GENRES: &[(&str, &str)] = &[
    ("16", "Soundtrack"),
    ("7", "Electronic"),
    ("20", "Alternative"),
    ("21", "Rock"),
    ("1153", "Metal"),
    ("14", "Pop"),
    ("18", "Hip-Hop/Rap"),
    ("15", "R&B/Soul"),
    ("17", "Dance"),
    ("11", "Jazz"),
    ("5", "Classical"),
    ("6", "Country"),
    ("2", "Blues"),
    ("24", "Reggae"),
    ("19", "World"),
    ("10", "Singer/Songwriter"),
    ("53", "Instrumental"),
];

// ---------------------------------------------------------------------------
// Storefront country
// ---------------------------------------------------------------------------

static COUNTRY: Mutex<String> = Mutex::new(String::new());

/// A two-letter Apple storefront code, lower case; anything else means "us".
pub fn normalize_country(value: &str) -> String {
    let code = value.trim().to_ascii_lowercase();
    if code.len() == 2 && code.bytes().all(|b| b.is_ascii_lowercase()) {
        code
    } else {
        "us".to_owned()
    }
}

pub fn set_country(value: &str) {
    if let Ok(mut country) = COUNTRY.lock() {
        *country = normalize_country(value);
    }
}

pub fn country() -> String {
    COUNTRY
        .lock()
        .ok()
        .map(|c| c.clone())
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| "us".to_owned())
}

// ---------------------------------------------------------------------------
// Transport
// ---------------------------------------------------------------------------

const BURST: f64 = 6.0;
const PER_SECOND: f64 = 20.0 / 60.0;
const MAX_WAIT: Duration = Duration::from_secs(25);

struct Bucket {
    tokens: f64,
    at: Option<Instant>,
}

static BUCKET: Mutex<Bucket> = Mutex::new(Bucket { tokens: BURST, at: None });

/// Waits for a Search API slot. Cached answers never get here.
fn take_token() -> Result<()> {
    let give_up = Instant::now() + MAX_WAIT;
    loop {
        let wait = {
            let mut bucket = BUCKET.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            if let Some(at) = bucket.at {
                bucket.tokens = (bucket.tokens + now.duration_since(at).as_secs_f64() * PER_SECOND).min(BURST);
            }
            bucket.at = Some(now);
            if bucket.tokens >= 1.0 {
                bucket.tokens -= 1.0;
                return Ok(());
            }
            Duration::from_secs_f64((1.0 - bucket.tokens) / PER_SECOND)
        };
        if Instant::now() + wait > give_up {
            return Err(anyhow!("Apple Music is busy; try again in a few seconds"));
        }
        std::thread::sleep(wait);
    }
}

/// A Search API call (`/search` or `/lookup`) in the current storefront.
fn itunes(path: &str, query: &[(&str, &str)]) -> Result<Value> {
    let country = country();
    let mut query = query.to_vec();
    query.push(("country", country.as_str()));
    cached_get_with(&format!("{SEARCH_API}/{path}"), &query, take_token)
        .map_err(|error| anyhow!("Apple Music: {error:#}"))
}

fn results(value: &Value) -> &[Value] {
    value.get("results").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

// ---------------------------------------------------------------------------
// Normalisers
// ---------------------------------------------------------------------------

fn text(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn opt_text(value: &Value, key: &str) -> Option<String> {
    Some(text(value, key)).filter(|s| !s.is_empty())
}

/// `{"label": "..."}` nodes in the old iTunes feeds.
fn label(value: &Value, key: &str) -> String {
    value.get(key).map(|v| text(v, "label")).unwrap_or_default()
}

/// Apple artwork URLs end in a size segment (`100x100bb.jpg`); any square size can be asked for.
pub(crate) fn artwork(url: &str, size: u32) -> String {
    match url.rfind('/') {
        Some(index) if url.contains("mzstatic.com") => format!("{}/{size}x{size}bb.jpg", &url[..index]),
        _ => url.to_owned(),
    }
}

/// Apple marks singles and EPs in the title ("Song - Single"); split that off into the kind.
pub(crate) fn split_kind(name: &str) -> (String, &'static str) {
    for (suffix, kind) in [(" - Single", "single"), (" - EP", "ep")] {
        if let Some(title) = name.strip_suffix(suffix) {
            return (title.trim().to_owned(), kind);
        }
    }
    (name.trim().to_owned(), "album")
}

fn date_of(value: &str) -> Option<String> {
    value.get(..10).filter(|d| d.len() == 10).map(str::to_owned)
}

fn year_of(date: &str) -> Option<i32> {
    date.get(..4).and_then(|y| y.parse().ok()).filter(|y| *y > 1900)
}

/// The numeric id at the end of an Apple Music URL (`…/artist/name/123?uo=2`).
fn id_from_url(url: &str) -> Option<String> {
    let path = url.split('?').next()?;
    let last = path.rsplit('/').next()?;
    let id = last.trim_start_matches("id");
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then(|| id.to_owned())
}

fn card(
    id: String,
    name: &str,
    artist: String,
    artist_id: Option<String>,
    art: &str,
    release_date: Option<String>,
    track_count: Option<u32>,
    explicit: bool,
) -> Option<AlbumCard> {
    if id.is_empty() || name.trim().is_empty() {
        return None;
    }
    let (title, kind) = split_kind(name);
    Some(AlbumCard {
        id,
        title,
        artist,
        artist_id,
        cover: artwork(art, 500),
        cover_large: artwork(art, 1200),
        year: release_date.as_deref().and_then(year_of),
        release_date,
        kind: kind.to_owned(),
        track_count,
        explicit,
        deezer_id: None,
    })
}

/// A `collection` from the Search or Lookup API.
pub(crate) fn album_from_collection(v: &Value) -> Option<AlbumCard> {
    if text(v, "wrapperType") != "collection" {
        return None;
    }
    let mut album = card(
        text(v, "collectionId"),
        &text(v, "collectionName"),
        text(v, "artistName"),
        opt_text(v, "artistId"),
        &text(v, "artworkUrl100"),
        date_of(&text(v, "releaseDate")),
        v.get("trackCount").and_then(Value::as_u64).map(|n| n as u32),
        text(v, "collectionExplicitness") == "explicit",
    )?;
    if album.kind == "album" && text(v, "collectionType").eq_ignore_ascii_case("compilation") {
        album.kind = "compile".to_owned();
    }
    Some(album)
}

/// An album from the RSS generator (`rss.marketingtools.apple.com`).
fn album_from_rss(v: &Value) -> Option<AlbumCard> {
    card(
        text(v, "id"),
        &text(v, "name"),
        text(v, "artistName"),
        opt_text(v, "artistId"),
        &text(v, "artworkUrl100"),
        date_of(&text(v, "releaseDate")),
        None,
        text(v, "contentAdvisoryRating").to_ascii_lowercase().starts_with("expl"),
    )
}

/// An entry of the old iTunes Store top-albums feed.
fn album_from_feed(v: &Value) -> Option<AlbumCard> {
    let id = v.get("id").and_then(|i| i.get("attributes")).map(|a| text(a, "im:id")).unwrap_or_default();
    let artist_url = v
        .get("im:artist")
        .and_then(|a| a.get("attributes"))
        .map(|a| text(a, "href"))
        .unwrap_or_default();
    let art = v
        .get("im:image")
        .and_then(Value::as_array)
        .and_then(|images| images.last())
        .map(|i| text(i, "label"))
        .unwrap_or_default();
    card(
        id,
        &label(v, "im:name"),
        label(v, "im:artist"),
        id_from_url(&artist_url),
        &art,
        date_of(&label(v, "im:releaseDate")),
        label(v, "im:itemCount").parse().ok(),
        false,
    )
}

fn artist_from(v: &Value) -> Option<ArtistCard> {
    let id = text(v, "artistId");
    let name = text(v, "artistName");
    (!id.is_empty() && !name.is_empty()).then(|| ArtistCard { id, name, picture: String::new(), fans: None })
}

fn track_from(v: &Value) -> Option<TrackRow> {
    if text(v, "wrapperType") != "track" || text(v, "kind") != "song" {
        return None;
    }
    let id = text(v, "trackId");
    if id.is_empty() {
        return None;
    }
    Some(TrackRow {
        id,
        title: text(v, "trackName"),
        artist: text(v, "artistName"),
        duration_seconds: v.get("trackTimeMillis").and_then(Value::as_u64).map(|ms| (ms / 1000) as u32).unwrap_or(0),
        disc: v.get("discNumber").and_then(Value::as_u64).unwrap_or(1) as u32,
        position: v.get("trackNumber").and_then(Value::as_u64).unwrap_or(0) as u32,
        explicit: text(v, "trackExplicitness") == "explicit",
        album_id: opt_text(v, "collectionId"),
        album_title: opt_text(v, "collectionName").map(|n| split_kind(&n).0),
        cover: opt_text(v, "artworkUrl100").map(|a| artwork(&a, 100)),
    })
}

/// "℗ 1997 XL Recordings Ltd" -> "XL Recordings Ltd".
pub(crate) fn label_from_copyright(copyright: &str) -> Option<String> {
    // Leading words that are only marks and years: "℗", "(P)", "2001,", "2019-2020", "℗2020".
    fn noise(word: &str) -> bool {
        let mut rest = word.trim_end_matches(',');
        for mark in ["℗", "©", "(P)", "(p)", "(C)", "(c)"] {
            rest = rest.strip_prefix(mark).unwrap_or(rest);
        }
        rest.is_empty()
            || (rest.len() >= 4
                && rest.chars().take(4).all(|c| c.is_ascii_digit())
                && rest.chars().all(|c| c.is_ascii_digit() || c == '-'))
    }
    let words: Vec<&str> = copyright.split_whitespace().collect();
    let skip = words.iter().take_while(|w| noise(w)).count();
    let rest = words[skip..].join(" ");
    (rest.len() > 1).then_some(rest)
}

// ---------------------------------------------------------------------------
// Charts
// ---------------------------------------------------------------------------

/// The country's most-played albums on Apple Music.
pub fn chart_albums(limit: u32) -> Result<Vec<AlbumCard>> {
    let url = format!("{RSS_API}/{}/music/most-played/{limit}/albums.json", country());
    let value = cached_get(&url, &[])?;
    Ok(feed_results(&value).iter().filter_map(album_from_rss).collect())
}

/// Artists of the most-played songs, in chart order, each pictured with that song's cover.
pub fn chart_artists(limit: usize) -> Result<Vec<ArtistCard>> {
    let url = format!("{RSS_API}/{}/music/most-played/50/songs.json", country());
    let value = cached_get(&url, &[])?;
    let mut seen = std::collections::HashSet::new();
    Ok(feed_results(&value)
        .iter()
        .filter_map(|song| {
            let mut artist = artist_from(song)?;
            artist.picture = artwork(&text(song, "artworkUrl100"), 500);
            Some(artist)
        })
        .filter(|a| seen.insert(a.id.clone()))
        .take(limit)
        .collect())
}

fn feed_results(value: &Value) -> &[Value] {
    value
        .get("feed")
        .and_then(|f| f.get("results"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// Top albums in one genre (an id from `GENRES`).
pub fn genre_chart(genre_id: &str, limit: u32) -> Result<Vec<AlbumCard>> {
    let url = format!("{SEARCH_API}/{}/rss/topalbums/limit={limit}/genre={genre_id}/json", country());
    let value = cached_get(&url, &[])?;
    let entries = match value.get("feed").and_then(|f| f.get("entry")) {
        Some(Value::Array(list)) => list.clone(),
        Some(single @ Value::Object(_)) => vec![single.clone()],
        _ => vec![],
    };
    Ok(entries.iter().filter_map(album_from_feed).collect())
}

pub fn genres() -> Vec<Genre> {
    GENRES
        .iter()
        .map(|(id, name)| Genre { id: (*id).to_owned(), name: (*name).to_owned(), picture: String::new() })
        .collect()
}

// ---------------------------------------------------------------------------
// Search and lookups
// ---------------------------------------------------------------------------

pub fn search_albums(term: &str, limit: u32) -> Result<Vec<AlbumCard>> {
    let limit = limit.to_string();
    let value = itunes("search", &[("term", term), ("media", "music"), ("entity", "album"), ("limit", &limit)])?;
    Ok(results(&value).iter().filter_map(album_from_collection).collect())
}

pub fn search_artists(term: &str, limit: u32) -> Result<Vec<ArtistCard>> {
    let limit = limit.to_string();
    let value = itunes("search", &[("term", term), ("media", "music"), ("entity", "musicArtist"), ("limit", &limit)])?;
    Ok(results(&value).iter().filter_map(artist_from).collect())
}

pub fn search_tracks(term: &str, limit: u32) -> Result<Vec<TrackRow>> {
    let limit = limit.to_string();
    let value = itunes("search", &[("term", term), ("media", "music"), ("entity", "song"), ("limit", &limit)])?;
    Ok(results(&value).iter().filter_map(track_from).collect())
}

pub struct AlbumLookup {
    pub album: AlbumCard,
    pub genre: Option<String>,
    pub label: Option<String>,
    pub tracks: Vec<TrackRow>,
}

/// One album and its tracks.
pub fn album(id: &str) -> Result<AlbumLookup> {
    let value = itunes("lookup", &[("id", id), ("entity", "song"), ("limit", "200")])?;
    let items = results(&value);
    let collection = items
        .iter()
        .find(|v| text(v, "wrapperType") == "collection")
        .ok_or_else(|| anyhow!("Album not found"))?;
    let album = album_from_collection(collection).ok_or_else(|| anyhow!("Album not found"))?;
    let mut tracks: Vec<TrackRow> = items.iter().filter_map(track_from).collect();
    tracks.sort_by_key(|t| (t.disc, t.position));
    Ok(AlbumLookup {
        genre: opt_text(collection, "primaryGenreName"),
        label: label_from_copyright(&text(collection, "copyright")),
        album,
        tracks,
    })
}

/// One artist and their releases (newest first). The artist's picture is their newest cover:
/// the Search API has no artist photos (the artist page prefers Fanart.tv's).
pub fn artist(id: &str) -> Result<(ArtistCard, Vec<AlbumCard>)> {
    let value = itunes("lookup", &[("id", id), ("entity", "album"), ("limit", "200")])?;
    let items = results(&value);
    let mut artist = items
        .iter()
        .find(|v| text(v, "wrapperType") == "artist")
        .and_then(artist_from)
        .ok_or_else(|| anyhow!("Artist not found"))?;
    let mut albums: Vec<AlbumCard> = items.iter().filter_map(album_from_collection).collect();
    albums.sort_by(|a, b| b.release_date.cmp(&a.release_date));
    if let Some(newest) = albums.iter().find(|a| a.kind == "album").or(albums.first()) {
        artist.picture = newest.cover.clone();
    }
    Ok((artist, albums))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn countries_are_two_letter_storefronts() {
        assert_eq!(normalize_country(" NO "), "no");
        assert_eq!(normalize_country("gb"), "gb");
        assert_eq!(normalize_country(""), "us");
        assert_eq!(normalize_country("usa"), "us");
        assert_eq!(normalize_country("u1"), "us");
    }

    #[test]
    fn artwork_urls_are_resized() {
        let url = "https://is1-ssl.mzstatic.com/image/thumb/Music116/v4/07/60/634904078164.png/100x100bb.jpg";
        assert_eq!(
            artwork(url, 600),
            "https://is1-ssl.mzstatic.com/image/thumb/Music116/v4/07/60/634904078164.png/600x600bb.jpg"
        );
        assert_eq!(artwork("https://example.com/a.jpg", 600), "https://example.com/a.jpg");
        assert_eq!(artwork("", 600), "");
    }

    #[test]
    fn singles_and_eps_are_split_from_the_title() {
        assert_eq!(split_kind("Song - Single"), ("Song".to_owned(), "single"));
        assert_eq!(split_kind("Tracks - EP"), ("Tracks".to_owned(), "ep"));
        assert_eq!(split_kind("Hyphen - Ated Album"), ("Hyphen - Ated Album".to_owned(), "album"));
    }

    #[test]
    fn labels_come_from_copyright_lines() {
        assert_eq!(label_from_copyright("℗ 1997 XL Recordings Ltd").as_deref(), Some("XL Recordings Ltd"));
        assert_eq!(label_from_copyright("© 2026 BBC").as_deref(), Some("BBC"));
        assert_eq!(label_from_copyright("(P) 2001, 2019 Columbia Records").as_deref(), Some("Columbia Records"));
        assert_eq!(label_from_copyright("℗2020 4AD Ltd").as_deref(), Some("4AD Ltd"));
        assert_eq!(label_from_copyright("℗ 2020"), None);
        assert_eq!(label_from_copyright(""), None);
    }

    #[test]
    fn ids_come_from_store_urls() {
        assert_eq!(id_from_url("https://music.apple.com/us/artist/radiohead/657515?uo=2").as_deref(), Some("657515"));
        assert_eq!(id_from_url("https://itunes.apple.com/us/artist/x/id12345?uo=2").as_deref(), Some("12345"));
        assert_eq!(id_from_url("https://music.apple.com/us/artist/radiohead"), None);
    }

    #[test]
    fn collections_become_album_cards() {
        let album = album_from_collection(&json!({
            "wrapperType": "collection", "collectionType": "Album", "collectionId": 1097861387,
            "artistId": 657515, "artistName": "Radiohead", "collectionName": "OK Computer",
            "artworkUrl100": "https://is1-ssl.mzstatic.com/image/thumb/a/b.png/100x100bb.jpg",
            "collectionExplicitness": "notExplicit", "trackCount": 12, "releaseDate": "1997-05-21T07:00:00Z"
        }))
        .expect("album");
        assert_eq!(album.id, "1097861387");
        assert_eq!(album.artist_id.as_deref(), Some("657515"));
        assert_eq!(album.year, Some(1997));
        assert_eq!(album.release_date.as_deref(), Some("1997-05-21"));
        assert_eq!(album.kind, "album");
        assert_eq!(album.track_count, Some(12));
        assert!(album.cover.ends_with("/500x500bb.jpg"));
        assert!(album.cover_large.ends_with("/1200x1200bb.jpg"));

        let single = album_from_collection(&json!({
            "wrapperType": "collection", "collectionId": 1, "artistName": "A", "collectionName": "Hit - Single"
        }))
        .expect("single");
        assert_eq!((single.title.as_str(), single.kind.as_str()), ("Hit", "single"));
        assert!(album_from_collection(&json!({ "wrapperType": "track", "collectionId": 1 })).is_none());
    }

    #[test]
    fn old_feed_entries_become_album_cards() {
        let album = album_from_feed(&json!({
            "im:name": { "label": "Dune: Part Three (Original Motion Picture Soundtrack)" },
            "im:image": [ { "label": "https://is1-ssl.mzstatic.com/x/55x55bb.png" }, { "label": "https://is1-ssl.mzstatic.com/x/170x170bb.png" } ],
            "im:itemCount": { "label": "24" },
            "im:artist": { "label": "Hans Zimmer", "attributes": { "href": "https://music.apple.com/us/artist/hans-zimmer/454295032?uo=2" } },
            "id": { "label": "https://music.apple.com/us/album/x/1?uo=2", "attributes": { "im:id": "1850000000" } },
            "im:releaseDate": { "label": "2026-12-18T00:00:00-07:00" }
        }))
        .expect("album");
        assert_eq!(album.id, "1850000000");
        assert_eq!(album.artist, "Hans Zimmer");
        assert_eq!(album.artist_id.as_deref(), Some("454295032"));
        assert_eq!(album.track_count, Some(24));
        assert_eq!(album.year, Some(2026));
        assert_eq!(album.cover, "https://is1-ssl.mzstatic.com/x/500x500bb.jpg");
    }

    #[test]
    fn tracks_keep_disc_position_and_duration() {
        let track = track_from(&json!({
            "wrapperType": "track", "kind": "song", "trackId": 5, "trackName": "Airbag", "artistName": "Radiohead",
            "trackTimeMillis": 287880, "discNumber": 1, "trackNumber": 1, "trackExplicitness": "notExplicit",
            "collectionId": 9, "collectionName": "OK Computer"
        }))
        .expect("track");
        assert_eq!((track.disc, track.position, track.duration_seconds), (1, 1, 287));
        assert_eq!(track.album_id.as_deref(), Some("9"));
        assert!(track_from(&json!({ "wrapperType": "track", "kind": "music-video", "trackId": 5 })).is_none());
    }

    #[test]
    fn the_bucket_allows_a_burst() {
        for _ in 0..3 {
            take_token().expect("token");
        }
    }

    // Live smoke tests against Apple: `cargo test --lib apple -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_charts_search_album_artist() {
        let chart = chart_albums(25).expect("chart");
        assert!(!chart.is_empty(), "chart albums");
        let artists = chart_artists(10).expect("artists");
        assert!(!artists.is_empty(), "chart artists");
        let soundtracks = genre_chart("16", 10).expect("genre chart");
        assert!(!soundtracks.is_empty(), "soundtrack chart");
        println!("chart={} artists={} soundtrack={}", chart.len(), artists.len(), soundtracks.len());

        let found = search_albums("radiohead ok computer", 5).expect("search");
        assert!(found.iter().any(|a| a.title == "OK Computer"));
        let lookup = album("1097861387").expect("album");
        assert_eq!(lookup.album.title, "OK Computer");
        assert_eq!(lookup.tracks.len(), 12);
        assert_eq!(lookup.tracks[0].title, "Airbag");
        println!("label={:?} genre={:?}", lookup.label, lookup.genre);
        let (artist, albums) = artist("657515").expect("artist");
        assert_eq!(artist.name, "Radiohead");
        assert!(albums.iter().any(|a| a.title == "OK Computer"));
    }
}
