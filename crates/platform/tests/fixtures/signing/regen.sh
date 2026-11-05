#!/bin/sh
# TEST-ONLY minisign fixtures for crates/platform (signed.rs, update.rs, models.rs tests)
# and CI's portable-updater test (.github/workflows/ci.yml).
#
# These keys are PUBLIC on purpose and protect nothing. They are trusted only
# under #[cfg(test)] and by the debug-only `test-update-key` feature; a unit
# test asserts no production key (packaging/keys/*.pub) is one of them.
# NEVER sign a release with them.
#
# Regenerate (needs minisign 0.11+), from this folder: sh regen.sh
set -eu
cd "$(dirname "$0")"
rm -f ./*.pub ./*.key ./*.minisig
for k in test-primary test-other; do
  minisign -G -W -f -p "$k.pub" -s "$k.key" >/dev/null
done
sign() { # <key> <file> <sig> <trusted comment> [flags]
  key=$1; f=$2; out=$3; tc=$4; shift 4
  minisign -S "$@" -s "$key.key" -m "$f" -x "$out" -t "$tc" >/dev/null
}
sign test-primary manifest.json  manifest.json.minisig               "instaconvert manifest v9.9.9"
sign test-other   manifest.json  manifest.json.other-key.minisig     "instaconvert manifest v9.9.9"
sign test-primary manifest.json  manifest.json.wrong-version.minisig "instaconvert manifest v9.9.8"
sign test-primary manifest.json  manifest.json.legacy.minisig        "instaconvert manifest v9.9.9" -l
sign test-primary bad-paths.json bad-paths.json.minisig              "instaconvert manifest v9.9.9"
echo "fixtures regenerated"
