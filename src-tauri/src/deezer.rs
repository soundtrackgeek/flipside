//! What is left of Deezer's public API in Flipside: finding the Deezer copy of an album so the
//! Deezer (Deemix) step can download it.
//!
//! Deezer stops answering unauthenticated API calls in January 2027. Every caller treats an
//! error here as "not on Deezer" and moves on to Usenet and Soulseek, so when the API goes
//! away only the Deezer step stops working. The store itself browses Apple Music (`apple.rs`).

use anyhow::{anyhow, Result};
use serde_json::Value;

use crate::catalog::{best_album_match, cached_get, AlbumCard};
use crate::identity::{edition_title_key, loose_artist_key};

const DEEZER: &str = "https://api.deezer.com";

fn deezer(path: &str, query: &[(&str, &str)]) -> Result<Value> {
    let value = cached_get(&format!("{DEEZER}{path}"), query)?;
    if let Some(error) = value.get("error") {
        let message = error.get("message").and_then(Value::as_str).unwrap_or("Deezer error");
        return Err(anyhow!("Deezer: {message}"));
    }
    Ok(value)
}

fn text(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn album_card(v: &Value) -> Option<AlbumCard> {
    let id = text(v, "id");
    if id.is_empty() {
        return None;
    }
    let artist = v.get("artist");
    let release_date = Some(text(v, "release_date")).filter(|d| !d.is_empty());
    let first = |keys: &[&str]| keys.iter().map(|k| text(v, k)).find(|s| !s.is_empty()).unwrap_or_default();
    Some(AlbumCard {
        deezer_id: Some(id.clone()),
        id,
        title: text(v, "title"),
        artist: artist.map(|a| text(a, "name")).unwrap_or_default(),
        artist_id: None,
        cover: first(&["cover_big", "cover_medium", "cover"]),
        cover_large: first(&["cover_xl", "cover_big", "cover_medium"]),
        year: release_date.as_deref().and_then(|d| d.get(..4)).and_then(|y| y.parse().ok()).filter(|y| *y > 1900),
        release_date,
        kind: text(v, "record_type"),
        track_count: v.get("nb_tracks").and_then(Value::as_u64).map(|n| n as u32),
        explicit: v.get("explicit_lyrics").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// The Deezer album matching an artist and title (its `id` and `deezer_id` are the Deezer id).
///
/// Albums often share their title with their lead single, and Deezer's search tends to list the
/// single first, so every title match is ranked (see `best_album_match`) and singles are never
/// returned. A miss makes Auto-get fall through to Usenet and Soulseek instead of saving a single.
pub fn resolve_album(artist: &str, title: &str) -> Result<Option<AlbumCard>> {
    let wanted_artist = loose_artist_key(artist);
    let wanted_title = edition_title_key(title);
    let queries = [
        format!("artist:\"{}\" album:\"{}\"", artist.replace('"', ""), title.replace('"', "")),
        format!("{artist} {title}"),
    ];
    for query in queries {
        let value = deezer("/search/album", &[("q", query.as_str()), ("limit", "20")])?;
        let found = best_album_match(
            value
                .get("data")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[])
                .iter()
                .filter_map(album_card)
                .filter(|a| loose_artist_key(&a.artist) == wanted_artist && edition_title_key(&a.title) == wanted_title),
        );
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn deezer_albums_carry_their_deezer_id() {
        let card = album_card(&json!({
            "id": 302127, "title": "Discovery", "artist": { "id": 27, "name": "Daft Punk" },
            "record_type": "album", "nb_tracks": 14, "release_date": "2001-03-07",
            "cover_xl": "https://cdn-images.dzcdn.net/x/1000x1000.jpg"
        }))
        .expect("card");
        assert_eq!(card.id, "302127");
        assert_eq!(card.deezer_id.as_deref(), Some("302127"));
        assert_eq!(card.year, Some(2001));
        assert_eq!(card.track_count, Some(14));
    }

    // Live: `cargo test --lib deezer -- --ignored`. Fails once Deezer closes its public API.
    #[test]
    #[ignore]
    fn live_resolve_album() {
        let found = resolve_album("Daft Punk", "Discovery").expect("search").expect("found");
        assert_eq!(found.deezer_id.as_deref(), Some("302127"));
    }
}
