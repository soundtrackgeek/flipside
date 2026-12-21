$ErrorActionPreference = "Stop"
$venv = Join-Path $env:LOCALAPPDATA "MusicTidal\venv"
python -m venv $venv
if ($LASTEXITCODE) { throw "Python 3.12 or 3.13 is required" }
& "$venv\Scripts\python.exe" -m pip install "tidalapi==0.8.10" "mutagen==1.48.1"
if ($LASTEXITCODE) { throw "Could not install tidalapi" }
Get-Command ffmpeg -ErrorAction Stop
