use anyhow::{bail, Context, Result};
use chrono::Utc;
use keyring::Entry;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use zeroize::Zeroizing;

const KEYRING_SERVICE: &str = "com.soundtrackgeek.flipside.tidal";
const KEYRING_USER: &str = "oauth";
const MAX_SEARCH_LENGTH: usize = 300;
#[derive(Debug, Clone, Serialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DeemixCredentialStatus {
    pub configured: bool,
    #[specta(type = crate::wire_enums::DeemixCredentialSource)]
    pub source: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DeemixConnectionTest {
    pub account_name: String,
    pub user_id: String,
    pub country: Option<String>,
    pub can_stream_hq: bool,
    pub can_stream_lossless: bool,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DeemixAlbumSearchRequest {
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DeemixAlbumMatch {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub year: Option<i32>,
    pub track_count: Option<u32>,
    pub record_type: Option<String>,
    pub explicit: bool,
    pub deezer_url: String,
    pub match_score: u8,
    #[specta(type = crate::wire_enums::DeemixAlbumMatchMatchLevel)]
    pub match_level: String,
    pub downloaded_at: Option<String>,
    pub downloaded_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DeemixAlbumSearchResponse {
    pub query: String,
    pub total: usize,
    pub matches: Vec<DeemixAlbumMatch>,
    pub searched_at: String,
}

fn credential_entry() -> Result<Entry> {
    Entry::new(KEYRING_SERVICE, KEYRING_USER)
        .context("Could not open Windows Credential Manager for Tidal")
}

fn stored_session() -> Result<Option<Zeroizing<String>>> {
    match credential_entry()?.get_password() {
        Ok(value) if !value.trim().is_empty() => Ok(Some(Zeroizing::new(value))),
        Ok(_) | Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => {
            Err(error).context("Could not read the Tidal session from Windows Credential Manager")
        }
    }
}

fn scalar_string(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(value) => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

fn flexible_bool(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(value)) => value.as_i64().is_some_and(|value| value != 0),
        Some(Value::String(value)) => matches!(value.as_str(), "1" | "true" | "TRUE"),
        _ => false,
    }
}

fn match_score(
    requested_title: &str,
    requested_artist: &str,
    requested_year: Option<i32>,
    title: &str,
    artist: &str,
    year: Option<i32>,
) -> (u8, String) {
    let requested_title = crate::identity::loose_key(requested_title);
    let requested_artist = crate::identity::loose_key(requested_artist);
    let title = crate::identity::loose_key(title);
    let artist = crate::identity::loose_key(artist);
    let title_exact = !requested_title.is_empty() && requested_title == title;
    let artist_exact = !requested_artist.is_empty() && requested_artist == artist;
    let mut score = 0u8;
    if title_exact {
        score = score.saturating_add(55);
    } else if !requested_title.is_empty()
        && !title.is_empty()
        && (title.contains(&requested_title) || requested_title.contains(&title))
    {
        score = score.saturating_add(30);
    }
    if artist_exact {
        score = score.saturating_add(30);
    } else if !requested_artist.is_empty()
        && !artist.is_empty()
        && (artist.contains(&requested_artist) || requested_artist.contains(&artist))
    {
        score = score.saturating_add(15);
    }
    if requested_year.is_some() && requested_year == year {
        score = score.saturating_add(15);
    }
    let level =
        if title_exact && artist_exact && requested_year.is_none_or(|value| year == Some(value)) {
            "exact"
        } else if title_exact && artist_exact {
            "likely"
        } else {
            "possible"
        };
    (score.min(100), level.to_string())
}

fn album_year(value: Option<&Value>) -> Option<i32> {
    let year = value?.as_str()?.get(0..4)?.parse::<i32>().ok()?;
    (1000..=3000).contains(&year).then_some(year)
}

fn parse_album_matches(
    payload: &Value,
    request: &DeemixAlbumSearchRequest,
    limit: usize,
) -> Result<(usize, Vec<DeemixAlbumMatch>)> {
    let data = payload
        .get("data")
        .and_then(Value::as_array)
        .context("Tidal returned an unreadable album search response")?;
    let total = payload
        .get("total")
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .unwrap_or(data.len());
    let mut matches = data
        .iter()
        .filter_map(|album| {
            let id = scalar_string(album.get("id"))?;
            if id.is_empty() || !id.chars().all(|character| character.is_ascii_digit()) {
                return None;
            }
            let title = album.get("title")?.as_str()?.trim().to_string();
            let artist = album.pointer("/artist/name")?.as_str()?.trim().to_string();
            if title.is_empty() || artist.is_empty() {
                return None;
            }
            let year = album_year(album.get("release_date"));
            let (match_score, match_level) = match_score(
                &request.title,
                &request.artist,
                request.year,
                &title,
                &artist,
                year,
            );
            Some(DeemixAlbumMatch {
                deezer_url: format!("https://tidal.com/browse/album/{id}"),
                id: format!("t-{id}"),
                title,
                artist,
                year,
                track_count: album
                    .get("nb_tracks")
                    .and_then(Value::as_u64)
                    .and_then(|value| u32::try_from(value).ok()),
                record_type: album
                    .get("record_type")
                    .and_then(Value::as_str)
                    .map(|value| value.chars().take(80).collect()),
                explicit: flexible_bool(album.get("explicit_lyrics")),
                match_score,
                match_level,
                downloaded_at: None,
                downloaded_path: None,
            })
        })
        .collect::<Vec<_>>();
    // An album and its title single score the same, so full albums with more tracks go first.
    let is_album = |m: &DeemixAlbumMatch| {
        m.record_type
            .as_deref()
            .is_some_and(|kind| kind.eq_ignore_ascii_case("album"))
    };
    matches.sort_by(|left, right| {
        right
            .match_score
            .cmp(&left.match_score)
            .then_with(|| is_album(right).cmp(&is_album(left)))
            .then_with(|| right.track_count.cmp(&left.track_count))
            .then_with(|| left.title.cmp(&right.title))
            .then_with(|| left.id.cmp(&right.id))
    });
    matches.truncate(limit);
    Ok((total, matches))
}

fn validate_search_request(request: &mut DeemixAlbumSearchRequest) -> Result<usize> {
    request.title = request
        .title
        .trim()
        .chars()
        .take(MAX_SEARCH_LENGTH)
        .collect();
    request.artist = request
        .artist
        .trim()
        .chars()
        .take(MAX_SEARCH_LENGTH)
        .collect();
    if request.title.is_empty() || request.artist.is_empty() {
        bail!("A Tidal album search needs both an artist and album title.")
    }
    if let Some(year) = request.year {
        if !(1000..=3000).contains(&year) {
            bail!("The Tidal search year is outside the supported range.")
        }
    }
    Ok(request.limit.unwrap_or(8).clamp(1, 25))
}

pub fn credential_status() -> Result<DeemixCredentialStatus> {
    let configured = stored_session()?.is_some();
    Ok(DeemixCredentialStatus {
        configured,
        source: if configured {
            "windowsCredentialManager".to_string()
        } else {
            "none".to_string()
        },
    })
}

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Mutex;

static SESSION_LOCK: Mutex<()> = Mutex::new(());

pub(crate) struct Worker {
    child: Child,
    output: BufReader<ChildStdout>,
    session: Option<Zeroizing<String>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn python() -> Result<std::path::PathBuf> {
    let path =
        std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Missing LocalAppData")?)
            .join("MusicTidal/venv/Scripts/python.exe");
    if !path.is_file() {
        bail!("Tidal helper is unavailable. Run tools/setup-tidal.ps1.");
    }
    Ok(path)
}

impl Worker {
    fn start(session: Option<Zeroizing<String>>) -> Result<Self> {
        let mut cmd = Command::new(python()?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd
            .args(["-I", "-c", include_str!("tidal.py")])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Could not launch the Tidal helper")?;
        let output = BufReader::new(child.stdout.take().context("Missing Tidal output")?);
        Ok(Self {
            child,
            output,
            session,
        })
    }

    pub(crate) fn connect() -> Result<(Self, Value)> {
        let token = stored_session()?.context("Sign in to Tidal in Settings first.")?;
        let req = json!({"op":"connect","session":token.as_str()});
        let mut worker = Self::start(Some(token))?;
        let profile = worker.call(req)?;
        Ok((worker, profile))
    }

    pub(crate) fn call(&mut self, request: Value) -> Result<Value> {
        let stdin = self.child.stdin.as_mut().context("Tidal helper stopped")?;
        writeln!(stdin, "{request}")?;
        let mut line = Zeroizing::new(String::new());
        self.output.read_line(&mut line)?;
        let response: Value = serde_json::from_str(&line)
            .context("Tidal helper failed. Run tools/setup-tidal.ps1.")?;
        if let Some(error) = response["error"].as_str() {
            bail!("{error}");
        }
        let token = response["session"]
            .as_str()
            .context("Missing Tidal session")?;
        if self.session.as_ref().map(|v| v.as_str()) != Some(token) {
            let _guard = SESSION_LOCK
                .lock()
                .map_err(|_| anyhow::anyhow!("Tidal session unavailable"))?;
            if self.session.is_none() || stored_session()? == self.session {
                credential_entry()?
                    .set_password(token)
                    .context("Could not store Tidal session")?;
            }
            self.session = Some(Zeroizing::new(token.to_owned()));
        }
        Ok(response["data"].clone())
    }
}

fn profile(data: Value) -> Result<DeemixConnectionTest> {
    let user_id = data["user"]
        .as_str()
        .context("Missing Tidal user")?
        .to_owned();
    Ok(DeemixConnectionTest {
        account_name: format!("Tidal {user_id}"),
        user_id,
        country: data["country"].as_str().map(str::to_owned),
        can_stream_hq: false,
        can_stream_lossless: false,
        message: "Connected to Tidal. Audio availability varies by track.".to_owned(),
    })
}

pub fn save_arl(_: String) -> Result<DeemixConnectionTest> {
    profile(Worker::start(None)?.call(json!({"op":"login"}))?)
}

pub fn delete_arl() -> Result<DeemixCredentialStatus> {
    let _guard = SESSION_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("Tidal session unavailable"))?;
    match credential_entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => credential_status(),
        Err(error) => Err(error).context("Could not remove Tidal sign-in"),
    }
}

pub fn test_connection() -> Result<DeemixConnectionTest> {
    profile(Worker::connect()?.1)
}

pub(crate) fn search(query: &str, limit: usize) -> Result<Value> {
    Worker::connect()?
        .0
        .call(json!({"op":"search","query":query,"limit":limit}))
}

pub(crate) fn search_albums_after_validation(
    mut request: DeemixAlbumSearchRequest,
) -> Result<DeemixAlbumSearchResponse> {
    let limit = validate_search_request(&mut request)?;
    let query = format!("{} {}", request.artist, request.title);
    let payload = search(&query, limit)?;
    let (total, matches) = parse_album_matches(&payload, &request, limit)?;
    Ok(DeemixAlbumSearchResponse {
        query,
        total,
        matches,
        searched_at: Utc::now().to_rfc3339(),
    })
}

pub fn search_albums(request: DeemixAlbumSearchRequest) -> Result<DeemixAlbumSearchResponse> {
    search_albums_after_validation(request)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranks_exact_album_matches_first() {
        let request = DeemixAlbumSearchRequest {
            title: "Meantime".to_string(),
            artist: "Helmet".to_string(),
            year: Some(1992),
            limit: Some(8),
        };
        let payload = json!({
            "error": {},
            "total": 2,
            "data": [
                {
                    "id": 11,
                    "title": "Meantime (Live)",
                    "release_date": "2020-01-01",
                    "nb_tracks": 10,
                    "record_type": "album",
                    "artist": { "name": "Helmet" }
                },
                {
                    "id": 22,
                    "title": "Meantime",
                    "release_date": "1992-06-23",
                    "nb_tracks": 10,
                    "record_type": "album",
                    "explicit_lyrics": true,
                    "artist": { "name": "Helmet" }
                }
            ]
        });
        let (total, matches) = parse_album_matches(&payload, &request, 8).expect("matches");
        assert_eq!(total, 2);
        assert_eq!(matches[0].id, "t-22");
        assert_eq!(matches[0].match_level, "exact");
        assert_eq!(matches[0].match_score, 100);
        assert!(matches[0].explicit);
        assert_eq!(matches[0].deezer_url, "https://tidal.com/browse/album/22");
    }
}
#[cfg(test)]
#[test]
#[ignore = "Interactive Tidal sign-in. Saves this app's session in Windows Credential Manager."]
fn tidal_interactive_login() {
    save_arl(String::new()).expect("Tidal browser login");
    assert!(credential_status().unwrap().configured);
    test_connection().expect("restore session");
}
