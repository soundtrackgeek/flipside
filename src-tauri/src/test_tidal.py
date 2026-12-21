"""Offline regression tests for the Tidal format policy and FFmpeg conversion."""
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch
import subprocess
import tidal


def track(codec="MP4A", quality="HIGH", encrypted=False):
    manifest = SimpleNamespace(is_encrypted=encrypted, get_codecs=lambda: codec,
                               get_urls=lambda: ["https://test.tidal.com/example"])
    stream = SimpleNamespace(audio_quality=quality, get_stream_manifest=lambda: manifest)
    return SimpleNamespace(duration=3, get_stream=lambda: stream)


class Quality(unittest.TestCase):
    def test_rejects_ineligible_sources_before_fetching(self):
        for item, output, allow in [(track(), "flac", True), (track(), "mp3_320", False),
                                    (track(encrypted=True), "mp3_320", True),
                                    (track(quality="LOW"), "mp3_128", True)]:
            with self.assertRaises(tidal.Failure):
                tidal.save_audio(item, None, output, allow)

    def test_flac_is_preferred(self):
        self.assertEqual(tidal.source_format(track("FLAC", "HI_RES_LOSSLESS"))[1], "flac")

    def test_aac_to_mp3(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(tidal.requests, "Session") as client:
            source = Path(folder) / "tone.m4a"
            subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "sine=duration=3",
                            "-c:a", "aac", str(source)], check=True)
            response = client.return_value.__enter__.return_value.get.return_value.__enter__.return_value
            response.status_code = 200
            response.iter_content.return_value = [source.read_bytes()]
            for rate in (128, 320):
                output = Path(folder) / f"{rate}.mp3.part"
                self.assertEqual(tidal.save_audio(track(), output, f"mp3_{rate}", True), "aac")
                self.assertEqual(round(tidal.File(output).info.bitrate / 1000), rate)


if __name__ == "__main__":
    unittest.main()
