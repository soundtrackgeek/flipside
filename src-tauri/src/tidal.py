"""Private JSON-lines worker. Only the parent holds persistent credentials."""
import json
import logging
import os
import shutil
import subprocess
import sys
import webbrowser
from pathlib import Path
from urllib.parse import urlsplit

import requests
from mutagen import File
import tidalapi

logging.disable(logging.CRITICAL)
sys.stdin.reconfigure(encoding="utf-8")
sys.stdout.reconfigure(encoding="utf-8")
session = tidalapi.Session()
session.audio_quality = tidalapi.Quality.hi_res_lossless
tracks = {}


class Failure(Exception):
    pass


def card(album):
    return dict(id=str(album.id), title=album.name, artist=dict(name=album.artist.name),
                release_date=str(album.available_release_date or "")[:10],
                record_type=str(album.type or "").lower(), nb_tracks=album.num_tracks,
                explicit_lyrics=album.explicit,
                cover=album.image(640) if album.cover else "")


def album_data(album):
    items = []
    while len(items) < album.num_tracks <= 500:
        batch = album.tracks(limit=100, offset=len(items))
        if not batch:
            break
        items.extend(batch)
    if not items or len(items) != album.num_tracks or len({(t.volume_num,t.track_num) for t in items}) != len(items):
        raise Failure("Tidal returned an incomplete track list.")
    rows = []
    for track in items:
        tracks[str(track.id)] = track
        rows.append(dict(id=str(track.id), title=track.name,
                         artists=[a.name for a in track.artists], track_number=track.track_num,
                         disc_number=track.volume_num or 1, duration_seconds=track.duration,
                         isrc=track.isrc, explicit=bool(track.explicit),
                         copyright=getattr(track, "copyright", None), composers=[], involved_people=[]))
    return dict(id="t-" + str(album.id), title=album.name, artist=album.artist.name,
                album_artists=[a.name for a in album.artists], year=album.year,
                release_date=card(album)["release_date"] or None, genres=[],
                label=getattr(album, "record_label", None), upc=album.upc,
                copyright=album.copyright, cover_url=album.image(1280) if album.cover else None,
                disc_total=max(t["disc_number"] for t in rows), tracks=rows)


def save_audio(track, path, quality):
    stream = track.get_stream()
    manifest = stream.get_stream_manifest()
    if manifest.is_encrypted:
        raise Failure("Encrypted Tidal audio is unsupported.")
    if stream.audio_quality not in ("LOSSLESS", "HI_RES_LOSSLESS") or "flac" not in manifest.get_codecs().lower():
        raise Failure(f"Tidal returned {stream.audio_quality} / {manifest.get_codecs()} instead of lossless FLAC.")
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        raise Failure("Install FFmpeg and restart the app to process Tidal audio.")
    source = path.with_suffix(".source")
    with requests.Session() as media, source.open("xb") as output:
        for url in manifest.get_urls():
            parsed = urlsplit(url)
            if parsed.scheme != "https" or not (parsed.hostname or "").endswith((".tidal.com", ".tidalhifi.com")):
                raise Failure("Unexpected Tidal media host.")
            with media.get(url, timeout=(15, 60), stream=True, allow_redirects=False) as response:
                if response.status_code != 200:
                    raise Failure("Tidal could not deliver the selected track.")
                for block in response.iter_content(262144):
                    output.write(block)
    codec = (["-c:a", "flac", "-f", "flac"] if quality == "flac" else
             ["-c:a", "libmp3lame", "-b:a", quality.split("_")[1] + "k", "-f", "mp3"])
    with source.open("rb") as file:
        container = "flac" if file.read(4) == b"fLaC" else "mov"
    result = subprocess.run([ffmpeg, "-nostdin", "-n", "-v", "error", "-xerror",
                             "-protocol_whitelist", "file", "-f", container,
                             "-i", str(source), "-map", "0:a:0", "-map_metadata", "-1", *codec, str(path)],
                            capture_output=True, timeout=600, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    source.unlink()
    if result.returncode or not path.stat().st_size:
        raise Failure("FFmpeg could not process the Tidal audio.")
    audio = File(path)
    if audio is None or not audio.info or abs(audio.info.length - track.duration) > 2:
        raise Failure("The downloaded audio length did not match the Tidal track.")


def run(req):
    op = req["op"]
    if op == "login":
        info, pending = session.login_oauth()
        url = info.verification_uri_complete
        if not url.startswith("https://"):
            url = "https://" + url
        if urlsplit(url).hostname != "link.tidal.com" or not webbrowser.open(url):
            raise Failure("Could not open Tidal sign-in in your browser.")
        pending.result(timeout=info.expires_in + 5)
    elif op == "connect":
        if not session.load_oauth_session(**json.loads(req["session"])):
            raise Failure("Sign in to Tidal again in Settings.")
    elif op == "search":
        albums = session.search(req["query"], models=[tidalapi.Album], limit=req["limit"])["albums"]
        return {"data": [card(a) for a in albums]}
    elif op == "album":
        return album_data(session.album(req["id"]))
    elif op == "track":
        save_audio(tracks[req["id"]], Path(req["path"]), req["quality"])
        return True
    else:
        raise Failure("Unknown Tidal operation.")
    return dict(user=str(session.user.id), country=session.country_code)


if __name__ == "__main__":
    for line in sys.stdin:
        try:
            data = run(json.loads(line))
            credentials = dict(token_type=session.token_type, access_token=session.access_token,
                               refresh_token=session.refresh_token)
            print(json.dumps(dict(data=data, session=json.dumps(credentials))), flush=True)
        except Exception as error:
            message = str(error) if isinstance(error, Failure) else "Tidal request failed. Check your connection and sign in again if necessary."
            print(json.dumps(dict(error=message)), flush=True)
            os._exit(1)
