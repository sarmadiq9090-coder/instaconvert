#!/usr/bin/env bash
# Fetch the OFL fonts listed in fonts.json into DIR (default $IC_FONTS or /home/user/ic-models/fonts)
# via the Google Fonts CSS API, then check each file's sha256 against fonts.json.
# A mismatch (Google re-released the font) fails: re-run fonts.py and re-measure the gate.
set -euo pipefail
DIR="${1:-${IC_FONTS:-/home/user/ic-models/fonts}}"; HERE="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$DIR"
python3 - "$HERE/fonts.json" <<'PY' | while read -r file fam wght sha; do
import json, re, sys
for f in json.load(open(sys.argv[1])):
    fam = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", " ", f["family"]).replace("I B M", "IBM").replace("E B ", "EB ").replace("P T ", "PT ")
    fam = {"IBMPlex Sans Arabic": "IBM Plex Sans Arabic", "IBMPlex Sans": "IBM Plex Sans", "IBMPlex Mono": "IBM Plex Mono",
           "IBMPlex Sans Condensed": "IBM Plex Sans Condensed", "PTSans": "PT Sans", "PTSerif": "PT Serif",
           "EBGaramond": "EB Garamond", "Source Sans3": "Source Sans 3", "Source Serif4": "Source Serif 4",
           "Baloo Bhaijaan2": "Baloo Bhaijaan 2"}.get(fam, fam)
    print(f["file"], fam.replace(" ", "+"), f["weight"], f["sha256"])
PY
  if [ ! -f "$DIR/$file" ]; then
    url=$(curl -sS -A "Mozilla/4.0" "https://fonts.googleapis.com/css2?family=${fam}:wght@${wght}" | grep -o "https://fonts.gstatic.com[^)]*" | head -1)
    curl -sS -f -o "$DIR/$file" "$url"
  fi
  echo "$sha  $DIR/$file" | sha256sum -c --quiet - || { echo "sha256 mismatch: $file" >&2; exit 1; }
done
echo "fonts OK in $DIR"
