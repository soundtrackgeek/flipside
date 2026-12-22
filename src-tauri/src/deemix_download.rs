use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use id3::frame::{ExtendedText, InvolvedPeopleList, InvolvedPeopleListItem, Picture, PictureType};
use id3::{Tag, TagLike, Version};
use metaflac::block::PictureType as FlacPictureType;
use metaflac::Tag as FlacTag;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
#[cfg(not(test))]
use tauri::AppHandle;
use tauri_specta::Event as _;
use url::Url;

const DEEMIX_USER_AGENT: &str = crate::http::BROWSER_USER_AGENT;
const MAX_ARTWORK_BYTES: u64 = 20 * 1024 * 1024;
const MAX_PATH_SEGMENT_CHARS: usize = 96;
static DOWNLOAD_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DeemixAlbumDownloadRequest {
    pub album_id: String,
    pub request_id: String,
    #[serde(default)]
    pub wish_list_item_id: Option<i64>,
    #[serde(default)]
    pub musicbrainz_release_group_id: Option<String>,
    #[serde(default)]
    pub expected_artist: String,
    #[serde(default)]
    pub expected_album: String,
    pub expected_year: Option<i32>,
    #[serde(default)]
    pub allow_duplicate: bool,
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DeemixAlbumDownloadPreflightRequest {
    pub album_id: String,
    #[serde(default)]
    pub wish_list_item_id: Option<i64>,
    #[serde(default)]
    pub musicbrainz_release_group_id: Option<String>,
    pub artist: String,
    pub album: String,
    pub year: Option<i32>,
}

#[derive(Debug, Clone, Serialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DeemixAlbumDownloadPreflight {
    pub already_downloaded: bool,
    pub destination_path: Option<String>,
    pub downloaded_at: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DeemixAlbumDownloadProgress {
    pub request_id: String,
    pub album_id: String,
    #[specta(type = crate::wire_enums::DeemixAlbumDownloadPhase)]
    pub phase: String,
    pub message: String,
    pub current_track: Option<String>,
    pub completed_tracks: usize,
    pub total_tracks: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DeemixAlbumDownloadSummary {
    pub request_id: String,
    pub album_id: String,
    pub artist: String,
    pub album: String,
    pub year: Option<i32>,
    #[specta(type = crate::wire_enums::DeemixDownloadQuality)]
    pub quality: String,
    pub destination_path: String,
    pub cover_path: Option<String>,
    pub warning: Option<String>,
    pub track_count: usize,
    pub completed_at: String,
}

#[derive(Debug, Clone)]
struct KnownDownload {
    destination_path: String,
    downloaded_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum DownloadQuality {
    Mp3_128,
    Mp3_320,
    Flac,
}

impl DownloadQuality {
    fn from_setting(value: &str) -> Self {
        match value {
            "mp3_128" => Self::Mp3_128,
            "flac" => Self::Flac,
            _ => Self::Mp3_320,
        }
    }

    fn setting_value(self) -> &'static str {
        match self {
            Self::Mp3_128 => "mp3_128",
            Self::Mp3_320 => "mp3_320",
            Self::Flac => "flac",
        }
    }

    fn display_name(self) -> &'static str {
        match self {
            Self::Mp3_128 => "MP3 128 kbps",
            Self::Mp3_320 => "MP3 320 kbps",
            Self::Flac => "FLAC",
        }
    }

    fn file_extension(self) -> &'static str {
        match self {
            Self::Mp3_128 | Self::Mp3_320 => "mp3",
            Self::Flac => "flac",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct AlbumMetadata {
    id: String,
    title: String,
    artist: String,
    album_artists: Vec<String>,
    release_date: Option<String>,
    year: Option<i32>,
    label: Option<String>,
    genres: Vec<String>,
    upc: Option<String>,
    copyright: Option<String>,
    cover_url: Option<String>,
    disc_total: u32,
    tracks: Vec<TrackMetadata>,
}

#[derive(Debug, Clone, Deserialize)]
struct TrackMetadata {
    id: String,

    title: String,
    artists: Vec<String>,
    track_number: u32,
    disc_number: u32,
    duration_seconds: u32,
    isrc: Option<String>,
    explicit: bool,
    copyright: Option<String>,
    composers: Vec<String>,
    involved_people: Vec<(String, String)>,

    #[serde(skip, default = "default_quality")]
    download_quality: DownloadQuality,
}

#[derive(Debug, Clone)]
struct Artwork {
    bytes: Vec<u8>,
    mime_type: String,
    extension: &'static str,
}

fn known_download_for_connection(
    conn: &Connection,
    album_id: &str,
    wish_list_item_id: Option<i64>,
    musicbrainz_release_group_id: Option<&str>,
) -> Result<Option<KnownDownload>> {
    let mut statement = conn.prepare(
        "
        SELECT destination_path, completed_at
        FROM deemix_downloads
        WHERE deezer_album_id = ?1
           OR (?2 IS NOT NULL AND musicbrainz_release_group_id = ?2)
           OR (?2 IS NULL AND ?3 IS NOT NULL AND wish_list_item_id = ?3)
        ORDER BY completed_at DESC, id DESC
        ",
    )?;
    let rows = statement.query_map(
        params![album_id, musicbrainz_release_group_id, wish_list_item_id],
        |row| {
            Ok(KnownDownload {
                destination_path: row.get(0)?,
                downloaded_at: row.get(1)?,
            })
        },
    )?;
    for row in rows {
        let download = row?;
        if Path::new(&download.destination_path).is_dir() {
            return Ok(Some(download));
        }
    }
    Ok(None)
}

fn record_download_receipt(
    conn: &Connection,
    input: &DeemixAlbumDownloadPreflightRequest,
    quality: &str,
    destination_path: &Path,
    cover_path: Option<&Path>,
    track_count: usize,
    completed_at: &str,
    source: &str,
) -> Result<()> {
    conn.execute(
        "
        INSERT INTO deemix_downloads (
            deezer_album_id, wish_list_item_id, musicbrainz_release_group_id,
            artist, album, year, quality, destination_path, cover_path,
            track_count, completed_at, source
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
        ON CONFLICT(deezer_album_id, destination_path) DO UPDATE SET
            wish_list_item_id = COALESCE(excluded.wish_list_item_id, deemix_downloads.wish_list_item_id),
            musicbrainz_release_group_id = COALESCE(excluded.musicbrainz_release_group_id, deemix_downloads.musicbrainz_release_group_id),
            artist = excluded.artist,
            album = excluded.album,
            year = excluded.year,
            quality = excluded.quality,
            cover_path = COALESCE(excluded.cover_path, deemix_downloads.cover_path),
            track_count = MAX(excluded.track_count, deemix_downloads.track_count),
            completed_at = excluded.completed_at,
            source = excluded.source
        ",
        params![
            &input.album_id,
            input.wish_list_item_id,
            input.musicbrainz_release_group_id.as_deref(),
            &input.artist,
            &input.album,
            input.year,
            quality,
            destination_path.to_string_lossy().as_ref(),
            cover_path.map(|path| path.to_string_lossy().into_owned()),
            track_count,
            completed_at,
            source,
        ],
    )
    .context("Could not record the Tidal download receipt")?;
    Ok(())
}

fn preflight_for_connection(
    conn: &Connection,
    root: &Path,
    organization: &str,
    quality: &str,
    input: &DeemixAlbumDownloadPreflightRequest,
    record_detected: bool,
) -> Result<DeemixAlbumDownloadPreflight> {
    if let Some(download) = known_download_for_connection(
        conn,
        &input.album_id,
        input.wish_list_item_id,
        input.musicbrainz_release_group_id.as_deref(),
    )? {
        return Ok(DeemixAlbumDownloadPreflight {
            already_downloaded: true,
            message: format!(
                "This album is already in the configured download folder: {}",
                download.destination_path
            ),
            destination_path: Some(download.destination_path),
            downloaded_at: Some(download.downloaded_at),
        });
    }

    let expected =
        destination_path_from_parts(root, &input.artist, &input.album, input.year, organization)?;
    if expected.is_dir() {
        let detected_at = Utc::now().to_rfc3339();
        if record_detected {
            record_download_receipt(
                conn,
                input,
                quality,
                &expected,
                None,
                0,
                &detected_at,
                "detected",
            )?;
        }
        return Ok(DeemixAlbumDownloadPreflight {
            already_downloaded: true,
            message: format!(
                "This album is already in the configured download folder: {}",
                expected.display()
            ),
            destination_path: Some(expected.to_string_lossy().into_owned()),
            downloaded_at: Some(detected_at),
        });
    }

    Ok(DeemixAlbumDownloadPreflight {
        already_downloaded: false,
        destination_path: None,
        downloaded_at: None,
        message: "This album is not currently in the configured download folder.".to_string(),
    })
}

#[cfg(not(test))]
pub fn preflight_album_for_app(
    app: &AppHandle,
    mut input: DeemixAlbumDownloadPreflightRequest,
) -> Result<DeemixAlbumDownloadPreflight> {
    validate_preflight_request(&mut input)?;
    let settings = crate::db::settings_for_app(app)?;
    let root = validate_download_root(&settings.deemix_download_path)?;
    let (conn, _) = crate::db::open(app)?;
    preflight_for_connection(
        &conn,
        &root,
        &settings.deemix_download_organization,
        &settings.deemix_download_quality,
        &input,
        true,
    )
}

#[cfg(not(test))]
pub fn download_album_for_app(
    app: &AppHandle,
    mut input: DeemixAlbumDownloadRequest,
) -> Result<DeemixAlbumDownloadSummary> {
    validate_request(&mut input)?;
    let _download_guard = DOWNLOAD_LOCK
        .lock()
        .map_err(|_| anyhow!("The Tidal download queue is unavailable."))?;
    let settings = crate::db::settings_for_app(app)?;
    let quality = DownloadQuality::from_setting(&settings.deemix_download_quality);
    let root = validate_download_root(&settings.deemix_download_path)?;
    let preflight_input = preflight_request_from_download(&input);
    let (preflight_conn, _) = crate::db::open(app)?;
    let preflight = preflight_for_connection(
        &preflight_conn,
        &root,
        &settings.deemix_download_organization,
        quality.setting_value(),
        &preflight_input,
        true,
    )?;
    drop(preflight_conn);
    if preflight.already_downloaded && !input.allow_duplicate {
        bail!(format!(
            "{} Use Download another copy if you intentionally want a second folder.",
            preflight.message
        ));
    }

    emit_progress(
        app,
        &input,
        "metadata",
        "Validating Tidal and loading album metadata…",
        None,
        0,
        0,
    );

    let (mut session, _) = crate::deemix::Worker::connect()?;
    let mut album: AlbumMetadata =
        serde_json::from_value(session.call(json!({"op":"album","id":&input.album_id[2..]}))?)
            .context("Could not read Tidal album metadata")?;
    if album.id != input.album_id || album.tracks.is_empty() {
        bail!("Tidal returned the wrong album or an empty track list.");
    }
    for track in &mut album.tracks {
        track.download_quality = quality;
    }
    let base_destination = destination_path(&root, &album, &settings.deemix_download_organization)?;
    let destination = if input.allow_duplicate {
        next_available_destination(&base_destination)?
    } else {
        base_destination
    };
    if destination.exists() {
        bail!(
            "The destination album folder already exists: {}. Existing files were not changed.",
            destination.display()
        );
    }

    let stage_name = format!(".flipside-download-{}-{}", album.id, input.request_id);
    let stage_path = root.join(stage_name);
    if stage_path.exists() {
        bail!("A staging folder for this download already exists. Try the download again.");
    }
    fs::create_dir(&stage_path).context("Could not create the Tidal staging folder")?;

    let result = download_album_to_stage(
        app,
        &input,
        &mut session,
        &mut album,
        &stage_path,
        settings.deemix_download_fallback,
    )
        .and_then(|(cover_name, warning)| {
            if destination.exists() {
                bail!(
                    "The destination album folder was created by another process. Existing files were not changed."
                );
            }
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)
                    .context("Could not create the configured album folder structure")?;
            }
            fs::rename(&stage_path, &destination)
                .context("Could not finalize the downloaded album folder")?;
            let cover_path = cover_name
                .as_deref()
                .map(|name| destination.join(name).to_string_lossy().into_owned());
            Ok(DeemixAlbumDownloadSummary {
                request_id: input.request_id.clone(),
                album_id: album.id.clone(),
                artist: album.artist.clone(),
                album: album.title.clone(),
                year: album.year,
                quality: quality.setting_value().to_string(),
                destination_path: destination.to_string_lossy().into_owned(),
                cover_path,
                warning,
                track_count: album.tracks.len(),
                completed_at: Utc::now().to_rfc3339(),
            })
        });

    match result {
        Ok(summary) => {
            let receipt_input = DeemixAlbumDownloadPreflightRequest {
                album_id: summary.album_id.clone(),
                wish_list_item_id: input.wish_list_item_id,
                musicbrainz_release_group_id: input.musicbrainz_release_group_id.clone(),
                artist: summary.artist.clone(),
                album: summary.album.clone(),
                year: summary.year,
            };
            let (conn, _) = crate::db::open(app)?;
            record_download_receipt(
                &conn,
                &receipt_input,
                &summary.quality,
                Path::new(&summary.destination_path),
                summary.cover_path.as_deref().map(Path::new),
                summary.track_count,
                &summary.completed_at,
                "download",
            )?;
            emit_progress(
                app,
                &input,
                "complete",
                &format!("Downloaded and tagged {} tracks: {}. {}", summary.track_count,
                    quality_breakdown(&album), summary.warning.as_deref().unwrap_or("")),
                None,
                summary.track_count,
                summary.track_count,
            );
            Ok(summary)
        }
        Err(error) => {
            if stage_path.exists() {
                let _ = fs::remove_dir_all(&stage_path);
            }
            emit_progress(
                app,
                &input,
                "failed",
                "The album download failed; staged files were removed.",
                None,
                0,
                album.tracks.len(),
            );
            Err(error)
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum TidalSource {
    Flac,
    Aac,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TrackReceipt<'a> {
    track_id: &'a str,
    disc_number: u32,
    track_number: u32,
    title: &'a str,
    file_name: String,
    source_format: TidalSource,
    output_quality: &'static str,
}

// Written inside staging so the receipt and the audio become visible together.
fn write_tidal_receipt(
    stage: &Path,
    album: &AlbumMetadata,
    saved: Vec<(String, TidalSource)>,
) -> Result<usize> {
    if saved.len() != album.tracks.len() || saved.is_empty() {
        bail!("Cannot write a Tidal receipt for an incomplete album.");
    }
    let tracks: Vec<_> = album.tracks.iter().zip(saved)
        .map(|(track, (file_name, source_format))| TrackReceipt {
            track_id: &track.id,
            disc_number: track.disc_number,
            track_number: track.track_number,
            title: &track.title,
            file_name,
            source_format,
            output_quality: track.download_quality.setting_value(),
        })
        .collect();
    let aac_count = tracks.iter().filter(|t| t.source_format == TidalSource::Aac).count();
    let receipt = json!({
        "schemaVersion": 1,
        "provider": "Tidal",
        "albumId": album.id.strip_prefix("t-").unwrap_or(&album.id),
        "artist": album.artist,
        "album": album.title,
        "completedAt": Utc::now().to_rfc3339(),
        "aacTrackCount": aac_count,
        "tracks": tracks,
    });
    fs::write(stage.join("tidal-receipt.json"), serde_json::to_vec_pretty(&receipt)?)
        .context("Could not save the Tidal track receipt")?;
    Ok(aac_count)
}

#[cfg(not(test))]
fn download_album_to_stage(
    app: &AppHandle,
    input: &DeemixAlbumDownloadRequest,
    session: &mut crate::deemix::Worker,
    album: &mut AlbumMetadata,
    stage_path: &Path,
    allow_aac: bool,
) -> Result<(Option<String>, Option<String>)> {
    emit_progress(
        app,
        input,
        "artwork",
        "Downloading album artwork…",
        None,
        0,
        album.tracks.len(),
    );
    let (artwork, cover_name, artwork_warning) = match album.cover_url.as_deref() {
        Some(cover_url) => match download_artwork(cover_url) {
            Ok(artwork) => {
                let cover_name = format!("cover.{}", artwork.extension);
                fs::write(stage_path.join(&cover_name), &artwork.bytes)
                    .context("Could not save the album cover")?;
                (Some(artwork), Some(cover_name), None)
            }
            Err(error) => {
                let warning = format!(
                    "Downloaded without artwork because Tidal artwork was unavailable: {error}"
                );
                emit_progress(
                    app,
                    input,
                    "artwork",
                    "Album artwork is unavailable; continuing with the audio download.",
                    None,
                    0,
                    album.tracks.len(),
                );
                (None, None, Some(warning))
            }
        },
        None => {
            let warning =
                "Downloaded without artwork because Tidal did not provide an album image."
                    .to_string();
            emit_progress(
                app,
                input,
                "artwork",
                "Tidal did not provide album artwork; continuing with the audio download.",
                None,
                0,
                album.tracks.len(),
            );
            (None, None, Some(warning))
        }
    };

    let mut saved = Vec::with_capacity(album.tracks.len());
    let mut used_names = HashSet::new();
    for index in 0..album.tracks.len() {
        let completed = index;
        let track_title = album.tracks[index].title.clone();
        emit_progress(
            app,
            input,
            "downloading",
            &format!("Downloading track {} of {}…", index + 1, album.tracks.len()),
            Some(track_title),
            completed,
            album.tracks.len(),
        );
        let track = &album.tracks[index];
        let file_name = unique_track_filename(track, album.disc_total, &mut used_names);
        let final_path = stage_path.join(&file_name);
        let part_path = stage_path.join(format!("{file_name}.part"));
        let source = session.call(json!({
            "op": "track", "id": track.id, "path": part_path,
            "quality": track.download_quality.setting_value(), "allowAac": allow_aac
        })).map_err(|error| anyhow!("Track {} ({}): {error}", index + 1, track.title))?;
        let source: TidalSource = serde_json::from_value(source)
            .with_context(|| format!("Unknown Tidal source format for {}", track.title))?;
        emit_progress(
            app,
            input,
            "tagging",
            &format!("Tagging track {} of {}…", index + 1, album.tracks.len()),
            Some(track.title.clone()),
            completed,
            album.tracks.len(),
        );
        write_audio_tags(&part_path, album, track, artwork.as_ref())
            .with_context(|| format!("Could not tag {}", track.title))?;
        fs::rename(&part_path, &final_path)
            .with_context(|| format!("Could not finalize {}", file_name))?;
        saved.push((file_name, source));
    }
    let aac_count = write_tidal_receipt(stage_path, album, saved)?;
    let mut notes = artwork_warning.into_iter().collect::<Vec<_>>();
    if aac_count > 0 {
        notes.push(format!("AAC converted to MP3 on {aac_count} of {} tracks.", album.tracks.len()));
    }
    Ok((cover_name, (!notes.is_empty()).then(|| notes.join(" "))))
}

#[cfg(not(test))]
#[allow(clippy::too_many_arguments)]
fn emit_progress(
    app: &AppHandle,
    input: &DeemixAlbumDownloadRequest,
    phase: &str,
    message: &str,
    current_track: Option<String>,
    completed_tracks: usize,
    total_tracks: usize,
) {
    let _ = crate::events::DeemixDownloadProgress(DeemixAlbumDownloadProgress {
        request_id: input.request_id.clone(),
        album_id: input.album_id.clone(),
        phase: phase.to_string(),
        message: message.to_string(),
        current_track,
        completed_tracks,
        total_tracks,
    })
    .emit(app);
}

fn validate_request(input: &mut DeemixAlbumDownloadRequest) -> Result<()> {
    let mut preflight = preflight_request_from_download(input);
    validate_preflight_request(&mut preflight)?;
    input.album_id = preflight.album_id;
    input.wish_list_item_id = preflight.wish_list_item_id;
    input.musicbrainz_release_group_id = preflight.musicbrainz_release_group_id;
    input.expected_artist = preflight.artist;
    input.expected_album = preflight.album;
    input.expected_year = preflight.year;
    input.request_id = input.request_id.trim().to_string();
    if input.request_id.is_empty()
        || input.request_id.len() > 64
        || !input
            .request_id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    {
        bail!("The Tidal download request ID is invalid.");
    }
    Ok(())
}

fn preflight_request_from_download(
    input: &DeemixAlbumDownloadRequest,
) -> DeemixAlbumDownloadPreflightRequest {
    DeemixAlbumDownloadPreflightRequest {
        album_id: input.album_id.clone(),
        wish_list_item_id: input.wish_list_item_id,
        musicbrainz_release_group_id: input.musicbrainz_release_group_id.clone(),
        artist: input.expected_artist.clone(),
        album: input.expected_album.clone(),
        year: input.expected_year,
    }
}

fn validate_preflight_request(input: &mut DeemixAlbumDownloadPreflightRequest) -> Result<()> {
    input.album_id = input.album_id.trim().to_string();
    let id = input.album_id.strip_prefix("t-").unwrap_or("");
    if id.is_empty() || id.len() > 20 || !id.bytes().all(|b| b.is_ascii_digit()) {
        bail!("The selected Tidal album ID is invalid.");
    }
    if input.wish_list_item_id.is_some_and(|id| id <= 0) {
        bail!("The Wish List download context is invalid.");
    }
    input.musicbrainz_release_group_id = input
        .musicbrainz_release_group_id
        .take()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty());
    if input
        .musicbrainz_release_group_id
        .as_deref()
        .is_some_and(|value| !is_uuid(value))
    {
        bail!("The MusicBrainz release-group context is invalid.");
    }
    input.artist = input.artist.trim().chars().take(300).collect();
    input.album = input.album.trim().chars().take(300).collect();
    if input.artist.is_empty() || input.album.is_empty() {
        bail!("The selected album needs an artist and title for the download preflight.");
    }
    if input
        .year
        .is_some_and(|year| !(1000..=3000).contains(&year))
    {
        bail!("The selected album year is outside the supported range.");
    }
    Ok(())
}

fn is_uuid(value: &str) -> bool {
    value.len() == 36
        && value.chars().enumerate().all(|(index, character)| {
            matches!(index, 8 | 13 | 18 | 23) && character == '-'
                || !matches!(index, 8 | 13 | 18 | 23) && character.is_ascii_hexdigit()
        })
}

fn default_quality() -> DownloadQuality {
    DownloadQuality::Flac
}
fn quality_breakdown(album: &AlbumMetadata) -> String {
    [
        DownloadQuality::Flac,
        DownloadQuality::Mp3_320,
        DownloadQuality::Mp3_128,
    ]
    .into_iter()
    .filter_map(|quality| {
        let count = album
            .tracks
            .iter()
            .filter(|track| track.download_quality == quality)
            .count();
        (count > 0).then(|| format!("{count} as {}", quality.display_name()))
    })
    .collect::<Vec<_>>()
    .join(", ")
}

#[cfg(not(test))]
fn validate_download_root(value: &str) -> Result<PathBuf> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        bail!("Choose a Tidal download folder in Settings > Providers first.");
    }
    let root = PathBuf::from(trimmed);
    if !root.is_absolute() {
        bail!("The configured Tidal download folder must be an absolute path.");
    }
    if !root.is_dir() {
        bail!("The configured Tidal download folder does not exist or is not a folder.");
    }
    root.canonicalize()
        .context("Could not resolve the configured Tidal download folder")
}

fn download_artwork(url: &str) -> Result<Artwork> {
    let parsed = Url::parse(url)?;
    if parsed.scheme() != "https" || parsed.host_str() != Some("resources.tidal.com") {
        bail!("Unexpected Tidal artwork URL");
    }
    let response = download_agent()
        .get(url)
        .set("Accept", "image/jpeg,image/png")
        .set("User-Agent", DEEMIX_USER_AGENT)
        .call()
        .map_err(|error| network_error(error, "Tidal album artwork"))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_ARTWORK_BYTES + 1)
        .read_to_end(&mut bytes)
        .context("Could not read the Tidal album artwork")?;
    if bytes.len() as u64 > MAX_ARTWORK_BYTES {
        bail!("The Tidal album artwork exceeded the safe size limit.");
    }
    let (mime_type, extension) = if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        ("image/jpeg", "jpg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        ("image/png", "png")
    } else {
        bail!("Tidal returned album artwork in an unsupported format.");
    };
    Ok(Artwork {
        bytes,
        mime_type: mime_type.to_string(),
        extension,
    })
}

fn write_audio_tags(
    path: &Path,
    album: &AlbumMetadata,
    track: &TrackMetadata,
    artwork: Option<&Artwork>,
) -> Result<()> {
    match track.download_quality {
        DownloadQuality::Mp3_128 | DownloadQuality::Mp3_320 => {
            write_mp3_tags(path, album, track, artwork)
        }
        DownloadQuality::Flac => write_flac_tags(path, album, track, artwork),
    }
}

fn write_mp3_tags(
    path: &Path,
    album: &AlbumMetadata,
    track: &TrackMetadata,
    artwork: Option<&Artwork>,
) -> Result<()> {
    let mut tag = Tag::new();
    tag.set_title(&track.title);
    tag.set_artist(track.artists.join("; "));
    tag.set_album(&album.title);
    tag.set_album_artist(album.album_artists.join("; "));
    tag.set_track(track.track_number);
    tag.set_total_tracks(u32::try_from(album.tracks.len()).unwrap_or(u32::MAX));
    tag.set_disc(track.disc_number);
    tag.set_total_discs(album.disc_total);
    if !album.genres.is_empty() {
        tag.set_genre(album.genres.join("; "));
    }
    if let Some(year) = album.year {
        tag.set_year(year);
    }
    if let Some(date) = &album.release_date {
        tag.set_text("TDRC", date);
    }
    if let Some(label) = &album.label {
        tag.set_text("TPUB", label);
    }
    if let Some(isrc) = &track.isrc {
        tag.set_text("TSRC", isrc);
    }
    if let Some(copyright) = track.copyright.as_ref().or(album.copyright.as_ref()) {
        tag.set_text("TCOP", copyright);
    }
    if track.duration_seconds > 0 {
        tag.set_text(
            "TLEN",
            (u64::from(track.duration_seconds) * 1000).to_string(),
        );
    }
    if !track.composers.is_empty() {
        tag.set_text("TCOM", track.composers.join("; "));
    }
    if !track.involved_people.is_empty() {
        tag.add_frame(InvolvedPeopleList {
            items: track
                .involved_people
                .iter()
                .map(|(role, name)| InvolvedPeopleListItem {
                    involvement: role.clone(),
                    involvee: name.clone(),
                })
                .collect(),
        });
    }
    if let Some(upc) = &album.upc {
        tag.add_frame(ExtendedText {
            description: "BARCODE".to_string(),
            value: upc.clone(),
        });
    }
    tag.add_frame(ExtendedText {
        description: "ITUNESADVISORY".to_string(),
        value: if track.explicit { "1" } else { "0" }.to_string(),
    });
    tag.add_frame(ExtendedText {
        description: "SOURCE".to_string(),
        value: "Tidal".to_string(),
    });
    tag.add_frame(ExtendedText {
        description: "SOURCEID".to_string(),
        value: track.id.clone(),
    });
    if let Some(artwork) = artwork {
        tag.add_frame(Picture {
            mime_type: artwork.mime_type.clone(),
            picture_type: PictureType::CoverFront,
            description: "cover".to_string(),
            data: artwork.bytes.clone(),
        });
    }
    tag.write_to_path(path, Version::Id3v24)
        .context("Could not write ID3 tags")?;
    Ok(())
}

fn write_flac_tags(
    path: &Path,
    album: &AlbumMetadata,
    track: &TrackMetadata,
    artwork: Option<&Artwork>,
) -> Result<()> {
    let mut tag = FlacTag::read_from_path(path).context("Could not read FLAC metadata")?;
    tag.set_vorbis("TITLE", vec![track.title.clone()]);
    tag.set_vorbis("ARTIST", track.artists.clone());
    tag.set_vorbis("ALBUM", vec![album.title.clone()]);
    tag.set_vorbis("ALBUMARTIST", album.album_artists.clone());
    tag.set_vorbis("TRACKNUMBER", vec![track.track_number.to_string()]);
    tag.set_vorbis("TRACKTOTAL", vec![album.tracks.len().to_string()]);
    tag.set_vorbis("DISCNUMBER", vec![track.disc_number.to_string()]);
    tag.set_vorbis("DISCTOTAL", vec![album.disc_total.to_string()]);
    if !album.genres.is_empty() {
        tag.set_vorbis("GENRE", album.genres.clone());
    }
    if let Some(date) = &album.release_date {
        tag.set_vorbis("DATE", vec![date.clone()]);
    } else if let Some(year) = album.year {
        tag.set_vorbis("DATE", vec![year.to_string()]);
    }
    if let Some(label) = &album.label {
        tag.set_vorbis("LABEL", vec![label.clone()]);
    }
    if let Some(isrc) = &track.isrc {
        tag.set_vorbis("ISRC", vec![isrc.clone()]);
    }
    if let Some(copyright) = track.copyright.as_ref().or(album.copyright.as_ref()) {
        tag.set_vorbis("COPYRIGHT", vec![copyright.clone()]);
    }
    if !track.composers.is_empty() {
        tag.set_vorbis("COMPOSER", track.composers.clone());
    }
    let mut people_by_role = HashMap::<String, Vec<String>>::new();
    for (role, name) in &track.involved_people {
        let key = role
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() {
                    character.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .collect::<String>();
        if !key.is_empty() {
            people_by_role.entry(key).or_default().push(name.clone());
        }
    }
    for (role, names) in people_by_role {
        tag.set_vorbis(role, names);
    }
    if let Some(upc) = &album.upc {
        tag.set_vorbis("BARCODE", vec![upc.clone()]);
    }
    tag.set_vorbis(
        "ITUNESADVISORY",
        vec![if track.explicit { "1" } else { "0" }.to_string()],
    );
    tag.set_vorbis("SOURCE", vec!["Tidal".to_string()]);
    tag.set_vorbis("SOURCEID", vec![track.id.clone()]);
    if let Some(artwork) = artwork {
        tag.add_picture(
            artwork.mime_type.clone(),
            FlacPictureType::CoverFront,
            artwork.bytes.clone(),
        );
    }
    tag.save().context("Could not write FLAC tags")?;
    Ok(())
}

fn destination_path(root: &Path, album: &AlbumMetadata, organization: &str) -> Result<PathBuf> {
    destination_path_from_parts(root, &album.artist, &album.title, album.year, organization)
}

fn destination_path_from_parts(
    root: &Path,
    artist: &str,
    album: &str,
    year: Option<i32>,
    organization: &str,
) -> Result<PathBuf> {
    let artist = safe_windows_segment(artist);
    let album_name = safe_windows_segment(album);
    let year_suffix = year.map(|year| format!(" ({year})")).unwrap_or_default();
    let destination = if organization == "artist_album_year_folders" {
        root.join(artist).join(format!("{album_name}{year_suffix}"))
    } else {
        root.join(format!("{artist} - {album_name}{year_suffix}"))
    };
    if destination.to_string_lossy().chars().count() > 245 {
        bail!("The generated album path is too long for reliable Windows file handling.");
    }
    Ok(destination)
}

fn next_available_destination(base: &Path) -> Result<PathBuf> {
    if !base.exists() {
        return Ok(base.to_path_buf());
    }
    let parent = base
        .parent()
        .context("The generated album destination has no parent folder")?;
    let name = base
        .file_name()
        .and_then(|value| value.to_str())
        .context("The generated album destination name is invalid")?;
    for copy_number in 2..=999 {
        let candidate = parent.join(format!("{name} [{copy_number}]"));
        if candidate.to_string_lossy().chars().count() > 245 {
            bail!("The generated duplicate album path is too long for reliable Windows file handling.");
        }
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    bail!("Could not choose a free folder name for another copy of this album.")
}

fn unique_track_filename(
    track: &TrackMetadata,
    disc_total: u32,
    used_names: &mut HashSet<String>,
) -> String {
    let title = safe_windows_segment(&track.title);
    let prefix = if disc_total > 1 {
        format!("{}-{:02}", track.disc_number, track.track_number)
    } else {
        format!("{:02}", track.track_number)
    };
    let extension = track.download_quality.file_extension();
    let mut file_name = format!("{prefix} {title}.{extension}");
    let key = file_name.to_lowercase();
    if !used_names.insert(key) {
        file_name = format!("{prefix} {title} [{}].{extension}", track.id);
        used_names.insert(file_name.to_lowercase());
    }
    file_name
}

fn safe_windows_segment(value: &str) -> String {
    let mut normalized = value
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                )
            {
                '_'
            } else {
                character
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches([' ', '.'])
        .chars()
        .take(MAX_PATH_SEGMENT_CHARS)
        .collect::<String>()
        .trim_matches([' ', '.'])
        .to_string();
    if normalized.is_empty() {
        normalized = "Unknown".to_string();
    }
    let stem = normalized
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    if reserved {
        normalized.push('_');
    }
    normalized
}

fn download_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(120))
        .timeout_write(Duration::from_secs(30))
        .redirects(0)
        .build()
}

fn network_error(error: ureq::Error, operation: &str) -> anyhow::Error {
    match error {
        ureq::Error::Status(status, _) => anyhow!("{operation} failed ({status})."),
        ureq::Error::Transport(_) => anyhow!("Could not reach Tidal for {operation}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_ids_and_rejects_staging_path_characters() {
        let mut valid = DeemixAlbumDownloadRequest {
            album_id: " t-240766 ".to_string(),
            request_id: "request-123_abc".to_string(),
            wish_list_item_id: Some(12),
            musicbrainz_release_group_id: Some("f3cd5c58-4f20-3c84-8d7f-cf12e6ba4ec8".to_string()),
            expected_artist: "Helmet".to_string(),
            expected_album: "Meantime".to_string(),
            expected_year: Some(1992),
            allow_duplicate: false,
        };
        validate_request(&mut valid).expect("valid request");
        assert_eq!(valid.album_id, "t-240766");
        valid.album_id = "240766".into();
        assert!(validate_request(&mut valid).is_err());
        let mut invalid = DeemixAlbumDownloadRequest {
            album_id: "t-240766".to_string(),
            request_id: "../escape".to_string(),
            wish_list_item_id: None,
            musicbrainz_release_group_id: None,
            expected_artist: "Helmet".to_string(),
            expected_album: "Meantime".to_string(),
            expected_year: Some(1992),
            allow_duplicate: false,
        };
        assert!(validate_request(&mut invalid).is_err());
    }

    #[test]
    fn sanitizes_windows_names_and_reserved_devices() {
        assert_eq!(safe_windows_segment("AC/DC: Live?"), "AC_DC_ Live_");
        assert_eq!(safe_windows_segment("CON"), "CON_");
        assert_eq!(safe_windows_segment("  Album...  "), "Album");
    }

    #[test]
    fn builds_flat_and_nested_album_destinations() {
        let album = fixture_album();
        assert_eq!(
            destination_path(Path::new(r"D:\Downloads"), &album, "flat_artist_album_year")
                .expect("flat"),
            Path::new(r"D:\Downloads").join("Helmet - Meantime (1992)")
        );
        assert_eq!(
            destination_path(
                Path::new(r"D:\Downloads"),
                &album,
                "artist_album_year_folders"
            )
            .expect("nested"),
            Path::new(r"D:\Downloads")
                .join("Helmet")
                .join("Meantime (1992)")
        );
    }

    #[test]
    fn preflight_detects_and_records_an_existing_album_folder() {
        let root = std::env::temp_dir().join(format!(
            "flipside-deemix-preflight-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        fs::create_dir_all(&root).expect("create preflight root");
        let expected = destination_path_from_parts(
            &root,
            "Helmet",
            "Meantime",
            Some(1992),
            "flat_artist_album_year",
        )
        .expect("expected destination");
        fs::create_dir_all(&expected).expect("create existing album folder");

        let conn = Connection::open_in_memory().expect("open database");
        crate::db::configure(&conn).expect("configure database");
        crate::db::migrate(&conn).expect("migrate database");
        let input = DeemixAlbumDownloadPreflightRequest {
            album_id: "t-240766".to_string(),
            wish_list_item_id: Some(7),
            musicbrainz_release_group_id: Some("f3cd5c58-4f20-3c84-8d7f-cf12e6ba4ec8".to_string()),
            artist: "Helmet".to_string(),
            album: "Meantime".to_string(),
            year: Some(1992),
        };
        let result = preflight_for_connection(
            &conn,
            &root,
            "flat_artist_album_year",
            "mp3_320",
            &input,
            true,
        )
        .expect("run preflight");

        assert!(result.already_downloaded);
        assert_eq!(result.destination_path.as_deref(), expected.to_str());
        let receipt_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM deemix_downloads", [], |row| {
                row.get(0)
            })
            .expect("count detected receipt");
        assert_eq!(receipt_count, 1);
        fs::remove_dir_all(&root).expect("remove preflight root");
    }

    #[test]
    fn chooses_a_numbered_folder_for_another_copy() {
        let root = std::env::temp_dir().join(format!(
            "flipside-deemix-duplicate-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        fs::create_dir_all(&root).expect("create duplicate root");
        let base = root.join("Helmet - Meantime (1992)");
        fs::create_dir_all(&base).expect("create base album folder");
        fs::create_dir_all(root.join("Helmet - Meantime (1992) [2]"))
            .expect("create second album folder");

        assert_eq!(
            next_available_destination(&base).expect("duplicate destination"),
            root.join("Helmet - Meantime (1992) [3]")
        );
        fs::remove_dir_all(&root).expect("remove duplicate root");
    }

    #[test]
    fn artist_wish_receipts_do_not_mark_other_release_groups_downloaded() {
        let root = std::env::temp_dir().join(format!(
            "flipside-deemix-artist-receipt-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        let downloaded = root.join("Pet Shop Boys - Please (1986)");
        fs::create_dir_all(&downloaded).expect("create downloaded album folder");
        let conn = Connection::open_in_memory().expect("open database");
        crate::db::configure(&conn).expect("configure database");
        crate::db::migrate(&conn).expect("migrate database");
        conn.execute(
            "
            INSERT INTO deemix_downloads (
                deezer_album_id, wish_list_item_id, musicbrainz_release_group_id,
                artist, album, year, quality, destination_path, track_count,
                completed_at, source
            ) VALUES (?1, 9, ?2, 'Pet Shop Boys', 'Please', 1986, 'mp3_320', ?3, 11,
                '2026-07-26T12:00:00Z', 'download')
            ",
            params![
                "101",
                "00000000-0000-4000-8000-000000000001",
                downloaded.to_string_lossy().as_ref()
            ],
        )
        .expect("insert artist album receipt");

        let other = known_download_for_connection(
            &conn,
            "102",
            Some(9),
            Some("00000000-0000-4000-8000-000000000002"),
        )
        .expect("look up other release group");
        assert!(other.is_none());
        fs::remove_dir_all(&root).expect("remove artist receipt root");
    }

    #[test]
    fn writes_complete_mp3_tags_and_embedded_cover() {
        let mut album = fixture_album();
        let track = fixture_track(DownloadQuality::Mp3_320);
        album.tracks.push(track.clone());
        let artwork = Artwork {
            bytes: vec![0xFF, 0xD8, 0xFF, 0xD9],
            mime_type: "image/jpeg".to_string(),
            extension: "jpg",
        };
        let path = std::env::temp_dir().join(format!(
            "flipside-deemix-tag-test-{}-{}.mp3",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        fs::write(&path, [0xFF, 0xFB, 0x90, 0x64, 0, 0, 0, 0]).expect("seed mp3");
        write_mp3_tags(&path, &album, &track, Some(&artwork)).expect("write tags");

        let tag = Tag::read_from_path(&path).expect("read tags");
        assert_eq!(tag.title(), Some("In The Meantime"));
        assert_eq!(tag.artist(), Some("Helmet"));
        assert_eq!(tag.album(), Some("Meantime"));
        assert_eq!(tag.album_artist(), Some("Helmet"));
        assert_eq!(tag.track(), Some(1));
        assert_eq!(tag.total_tracks(), Some(1));
        assert_eq!(tag.disc(), Some(1));
        assert_eq!(tag.year(), Some(1992));
        assert_eq!(
            tag.get("TPUB").and_then(|frame| frame.content().text()),
            Some("Interscope")
        );
        assert_eq!(
            tag.get("TSRC").and_then(|frame| frame.content().text()),
            Some("USIR19200541")
        );
        assert_eq!(tag.pictures().count(), 1);
        fs::remove_file(&path).expect("remove tag test file");
    }

    #[test]
    fn writes_complete_mp3_tags_without_optional_artwork() {
        let mut album = fixture_album();
        album.cover_url = None;
        let track = fixture_track(DownloadQuality::Mp3_320);
        album.tracks.push(track.clone());
        let path = std::env::temp_dir().join(format!(
            "flipside-deemix-no-cover-tag-test-{}-{}.mp3",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        fs::write(&path, [0xFF, 0xFB, 0x90, 0x64, 0, 0, 0, 0]).expect("seed mp3");

        write_mp3_tags(&path, &album, &track, None).expect("write tags without artwork");

        let tag = Tag::read_from_path(&path).expect("read tags without artwork");
        assert_eq!(tag.album(), Some("Meantime"));
        assert_eq!(tag.pictures().count(), 0);
        fs::remove_file(&path).expect("remove no-cover tag test file");
    }

    #[test]
    fn writes_complete_flac_tags_and_embedded_cover() {
        let mut album = fixture_album();
        let track = fixture_track(DownloadQuality::Flac);
        album.tracks.push(track.clone());
        let artwork = Artwork {
            bytes: vec![0xFF, 0xD8, 0xFF, 0xD9],
            mime_type: "image/jpeg".to_string(),
            extension: "jpg",
        };
        let path = std::env::temp_dir().join(format!(
            "flipside-deemix-tag-test-{}-{}.flac",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        let mut minimal_flac = b"fLaC".to_vec();
        minimal_flac.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
        minimal_flac.extend_from_slice(&[0; 34]);
        fs::write(&path, minimal_flac).expect("seed FLAC");
        write_flac_tags(&path, &album, &track, Some(&artwork)).expect("write FLAC tags");

        let tag = FlacTag::read_from_path(&path).expect("read FLAC tags");
        assert_eq!(
            tag.get_vorbis("TITLE")
                .expect("title tag")
                .collect::<Vec<_>>(),
            vec!["In The Meantime"]
        );
        assert_eq!(
            tag.get_vorbis("ALBUMARTIST")
                .expect("album artist tag")
                .collect::<Vec<_>>(),
            vec!["Helmet"]
        );
        assert_eq!(tag.pictures().count(), 1);
        fs::remove_file(&path).expect("remove FLAC tag test file");
    }

    #[test]
    fn receipt_distinguishes_sources_for_identical_mp3_quality_across_discs() {
        let dir = std::env::temp_dir().join(format!("tidal-receipt-{}-{}", std::process::id(), Utc::now().timestamp_nanos_opt().unwrap()));
        fs::create_dir(&dir).unwrap();
        let mut album = fixture_album();
        let first = fixture_track(DownloadQuality::Mp3_320);
        let mut second = first.clone();
        second.id = "999".into();
        second.disc_number = 2;
        album.tracks = vec![first, second];
        let saved = vec![("1-01 First.mp3".into(), TidalSource::Flac),
                         ("2-01 Blå.mp3".into(), TidalSource::Aac)];
        assert!(write_tidal_receipt(&dir, &album, saved[..1].to_vec()).is_err());
        let path = dir.join("tidal-receipt.json");
        assert!(!path.exists());
        assert_eq!(write_tidal_receipt(&dir, &album, saved).unwrap(), 1);
        let data: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
        assert_eq!(data["albumId"], "240766");
        assert_eq!(data["aacTrackCount"], 1);
        let tracks = &data["tracks"];
        assert_eq!(tracks[0]["sourceFormat"], "flac");
        assert_eq!(tracks[1]["sourceFormat"], "aac");
        assert_eq!(tracks[1]["discNumber"], 2);
        assert_eq!(tracks[1]["fileName"], "2-01 Blå.mp3");
        assert_eq!(tracks[1]["trackId"], "999");
        for track in tracks.as_array().unwrap() {
            assert_eq!(track["outputQuality"], "mp3_320");
        }
        assert!(serde_json::from_str::<TidalSource>(r#""unknown""#).is_err());
    }

    fn fixture_track(download_quality: DownloadQuality) -> TrackMetadata {
        TrackMetadata {
            id: "2445707".to_string(),

            title: "In The Meantime".to_string(),
            artists: vec!["Helmet".to_string()],
            track_number: 1,
            disc_number: 1,
            duration_seconds: 188,
            isrc: Some("USIR19200541".to_string()),
            explicit: false,
            copyright: Some("1992 Interscope".to_string()),
            composers: vec!["Page Hamilton".to_string()],
            involved_people: vec![("producer".to_string(), "Steve Albini".to_string())],

            download_quality,
        }
    }

    fn fixture_album() -> AlbumMetadata {
        AlbumMetadata {
            id: "t-240766".to_string(),
            title: "Meantime".to_string(),
            artist: "Helmet".to_string(),
            album_artists: vec!["Helmet".to_string()],
            release_date: Some("1992-06-23".to_string()),
            year: Some(1992),
            label: Some("Interscope".to_string()),
            genres: vec!["Alternative".to_string()],
            upc: Some("606949216221".to_string()),
            copyright: Some("1992 Interscope".to_string()),
            cover_url: Some(
                "https://cdn-images.dzcdn.net/images/cover/hash/1000x1000.jpg".to_string(),
            ),
            disc_total: 1,
            tracks: Vec::new(),
        }
    }
}
#[cfg(test)]
#[test]
#[ignore = "Requires Tidal sign-in and downloads one track to temporary storage."]
fn tidal_live_track() {
    let results = crate::deemix::search("Tim Atack The Mother of All Cons", 10).unwrap();
    let card = results["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| {
            a["title"]
                .as_str()
                .unwrap_or_default()
                .to_lowercase()
                .starts_with("the mother of all cons")
                && a["artist"]["name"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("Tim Atack")
        })
        .expect("album match");
    let (mut worker, _) = crate::deemix::Worker::connect().unwrap();
    let album: AlbumMetadata = serde_json::from_value(
        worker
            .call(serde_json::json!({"op":"album","id":card["id"]}))
            .unwrap(),
    )
    .unwrap();
    println!("Matched {} tracks", album.tracks.len());
    let track = &album.tracks[0];
    let dir = std::env::temp_dir().join(format!("tidal-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("track.flac.part");
    let result =
        worker.call(serde_json::json!({"op":"track","id":track.id,"path":path,"quality":"flac"}));
    if result.is_ok() {
        let art = download_artwork(album.cover_url.as_ref().unwrap()).unwrap();
        write_audio_tags(&path, &album, track, Some(&art)).unwrap();
        assert!(fs::read(&path).unwrap().starts_with(b"fLaC"));
    }
    fs::remove_dir_all(dir).unwrap();
    result.unwrap();
}

#[cfg(test)]
#[test]
#[ignore = "Requires Tidal sign-in and downloads a single AAC track to temporary storage"]
fn live_tidal_aac_fallback() {
    let card = crate::deezer::resolve_album("Girls Aloud", "Out Of Control (Deluxe)").unwrap().unwrap();
    let id = card.id.strip_prefix("t-").unwrap();
    let (mut worker, _) = crate::deemix::Worker::connect().unwrap();
    let check = worker.call(serde_json::json!({"op":"verify","id":id})).unwrap();
    println!("{}: {check}", card.title);
    assert_eq!(check["status"], "aac");
    let index = check["detail"].as_str().unwrap().split_whitespace().nth(1).unwrap().parse::<usize>().unwrap() - 1;
    let album: AlbumMetadata = serde_json::from_value(worker.call(serde_json::json!({"op":"album","id":id})).unwrap()).unwrap();
    let track = &album.tracks[index];
    let path = std::env::temp_dir().join(format!("tidal-aac-{}.mp3.part",std::process::id()));
    let result = worker.call(serde_json::json!({"op":"track","id":track.id,"path":path,"quality":"mp3_320","allowAac":true})).unwrap();
    let probe = std::process::Command::new("ffprobe").args(["-v","error","-select_streams","a:0","-show_entries","stream=codec_name,bit_rate","-of","csv=p=0"]).arg(&path).output().unwrap();
    fs::remove_file(path).unwrap();
    assert_eq!(result, "aac");
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "mp3,320000");
}
