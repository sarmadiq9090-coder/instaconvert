#!/usr/bin/env python3
"""Writes THIRD-PARTY-NOTICES.txt: everything third-party that InstaConvert ships,
with its licence and the full licence texts (each distinct text once).

    python3 packaging/make_notices.py           # rewrite the file
    python3 packaging/make_notices.py --check   # fail if it is out of date

Sources, so nothing is listed by hand that the build can tell:
- Rust crates: `cargo metadata --locked --filter-platform x86_64-pc-windows-msvc`
  for the binaries we ship (instaconvert.exe = `app`, instaconvert-worker.exe =
  `worker-bin`, and instaconvert-shell.dll, its own workspace in
  packaging/shell-ext). Normal dependencies only: build and dev dependencies are
  not shipped. Our own path crates are skipped; the licence files each crate
  ships are included.
- Fonts: every font file under FONT_DIRS must be covered there, with its OFL
  licence file next to it, so a new font cannot slip past the check.
- Models and ONNX Runtime: the MANIFEST in crates/models/src/lib.rs (name, file,
  source URL, SPDX licence, core pack or download on request). A licence with no
  text in LICENCE_TEXTS fails the run.
- PDFium: the release pinned in packaging/pins.toml; its licences (and those of
  the libraries bundled in it) come from that build and ship in licenses/pdfium.

Same approach as InstaFind's packaging/make_notices.py. The MSIX and the
portable zip ship the file in licenses/. Rerun after any Cargo.lock, font,
model or pins change; CI (ci.yml, job "static") runs --check.
"""
import argparse
import json
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "THIRD-PARTY-NOTICES.txt")
TARGET = "x86_64-pc-windows-msvc"
# (manifest, root packages, what they build)
BINARIES = [
    ("Cargo.toml", ["app", "worker-bin"], "instaconvert.exe, instaconvert-worker.exe"),
    ("packaging/shell-ext/Cargo.toml", ["instaconvert-shell"], "instaconvert-shell.dll"),
]
LICENSE_FILE = re.compile(r"^(licen[cs]e|copying|notice|copyright|unlicense)([-_.].*)?$", re.I)
# Font folders: (folder, file pattern, licence file, what the fonts are, where they are used).
FONT_DIRS = [
    ("ui/core/fonts", r"\.(woff2|ttf|otf)$", "OFL.txt",
     "IBM Plex Sans Arabic, IBM Plex Sans, IBM Plex Mono; Noto Naskh Arabic", "the app's window (embedded in instaconvert.exe)"),
    ("exporters/pdf-ocr/fonts", r"\.(woff2|ttf|otf)$", "OFL.txt",
     "Noto Naskh Arabic, Noto Sans (see FONTS.txt)", "the invisible text layer of searchable PDFs (embedded, subset)"),
]
MODELS_RS = "crates/models/src/lib.rs"
# SPDX licence -> full text in this repository, for the models and runtimes.
LICENCE_TEXTS = {
    "Apache-2.0": "packaging/licenses/Apache-2.0.txt",  # the repo LICENSE is proprietary now
    "MIT": "packaging/msix/licenses/onnxruntime-LICENSE.txt",
}
# Model file -> licence holder, for the notice (the MANIFEST has the SPDX id and the source).
MODEL_HOLDERS = {
    "PP-OCRv6_rec_small.onnx": "PaddlePaddle Authors (PaddleOCR), ONNX export by RapidAI (RapidOCR)",
    "arabic_PP-OCRv5_rec_mobile.onnx": "PaddlePaddle Authors (PaddleOCR), ONNX export by RapidAI (RapidOCR)",
    "indic_crnn_v1.onnx": "FastKiwi (Sarmad), this repository (engines/indic-digits/train)",
    "libonnxruntime.so.1.23.2": "Microsoft Corporation (ONNX Runtime)",
    "onnxruntime.dll": "Microsoft Corporation (ONNX Runtime)",
    "tessdata_best_eng.traineddata": "Tesseract contributors (tesseract-ocr/tessdata_best 4.1.0)",
    "tessdata_best_ara.traineddata": "Tesseract contributors (tesseract-ocr/tessdata_best 4.1.0)",
}
OTHER = [
    ("Fluent UI System Icons", "MIT", "Microsoft Corporation", "https://github.com/microsoft/fluentui-system-icons",
     "the app's icons (ui/core/icons.js)"),
]


def run_metadata(manifest):
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET,
         "--manifest-path", os.path.join(ROOT, manifest)],
        cwd=ROOT, check=True, capture_output=True, text=True, encoding="utf-8",
    ).stdout
    return json.loads(out)


def shipped(meta, roots):
    """Third-party packages reachable from `roots` through normal dependencies."""
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    by_id = {p["id"]: p for p in meta["packages"]}
    start = [p["id"] for p in meta["packages"] if p["name"] in roots and p["source"] is None]
    if len(start) != len(roots):
        sys.exit(f"cargo metadata: expected packages {roots}, found {len(start)}")
    seen, todo = set(start), list(start)
    while todo:
        cur = todo.pop()
        for dep in nodes[cur]["deps"]:
            if any(k["kind"] is None for k in dep["dep_kinds"]) and dep["pkg"] not in seen:
                seen.add(dep["pkg"])
                todo.append(dep["pkg"])
    return [by_id[i] for i in seen if by_id[i]["source"] is not None]


def read_text(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        return f.read().strip().replace("\r\n", "\n")


def license_texts(pkg):
    folder = os.path.dirname(pkg["manifest_path"])
    texts = []
    for name in sorted(os.listdir(folder)):
        path = os.path.join(folder, name)
        if LICENSE_FILE.match(name) and os.path.isfile(path):
            texts.append((name, read_text(path)))
    if pkg.get("license_file"):
        path = os.path.join(folder, pkg["license_file"])
        if os.path.isfile(path) and not any(n == os.path.basename(path) for n, _ in texts):
            texts.append((os.path.basename(path), read_text(path)))
    return texts


def models():
    """The MANIFEST entries of crates/models: dicts with name, file, url, licence, os, core."""
    with open(os.path.join(ROOT, MODELS_RS), encoding="utf-8") as f:
        src = f.read()
    body = src[src.index("pub static MANIFEST"):]
    body = body[:body.index("\n];")]
    out = []
    for block in re.findall(r"Spec \{(.*?)\n    \},", body, re.S):
        def field(k, block=block):
            m = re.search(rf"^\s*{k}: (.+?),\s*$", block, re.M)
            if not m:
                sys.exit(f"{MODELS_RS}: a MANIFEST entry has no `{k}`")
            return m.group(1)
        q = lambda s: s.strip('"')  # noqa: E731
        os_ = field("os")
        out.append({
            "name": q(field("name")), "file": q(field("file")), "url": q(field("url")),
            "licence": q(field("licence")), "core": field("core") == "true",
            "os": None if os_ == "None" else re.sub(r'Some\("(.+)"\)', r"\1", os_),
        })
    if not out or len(out) != body.count("Spec {"):
        sys.exit(f"{MODELS_RS}: could not read the MANIFEST")
    return out


def pdfium_release():
    with open(os.path.join(ROOT, "packaging/pins.toml"), encoding="utf-8") as f:
        m = re.search(r'^\[pdfium\]\s*\nrelease = "([^"]+)"', f.read(), re.M)
    if not m:
        sys.exit("packaging/pins.toml: no [pdfium] release")
    return m.group(1)


class Texts:
    """Each distinct licence text once, referred to by number."""

    def __init__(self):
        self.texts, self.numbers = [], {}

    def ref(self, text):
        key = re.sub(r"\s+", " ", text)
        if key not in self.numbers:
            self.texts.append(text)
            self.numbers[key] = len(self.texts)
        return self.numbers[key]


def render():
    texts = Texts()
    crates, used_by = {}, {}
    for manifest, roots, what in BINARIES:
        for p in shipped(run_metadata(manifest), roots):
            crates[(p["name"], p["version"])] = p
            used_by.setdefault((p["name"], p["version"]), set()).add(what)
    lines = [
        "InstaConvert: third-party notices",
        "",
        "InstaConvert is proprietary (LICENSE, NOTICE). It ships or downloads the",
        "third-party software and data below, each under its own licence. Generated by",
        "packaging/make_notices.py from Cargo.lock, the font folders, the model manifest",
        "(crates/models) and packaging/pins.toml; do not edit by hand.",
        "",
    ]

    # Fonts.
    lines += ["=" * 78, "FONTS (SIL Open Font License 1.1)", ""]
    for folder, pattern, lic, names, use in FONT_DIRS:
        path = os.path.join(ROOT, folder)
        files = sorted(f for f in os.listdir(path) if re.search(pattern, f, re.I))
        lic_path = os.path.join(path, lic)
        if not files:
            sys.exit(f"{folder}: no font files (update FONT_DIRS)")
        if not os.path.isfile(lic_path):
            sys.exit(f"{folder}: {lic} is missing: every shipped font needs its licence text")
        text = read_text(lic_path)
        if "SIL OPEN FONT LICENSE" not in text.upper():
            sys.exit(f"{folder}/{lic} is not the SIL Open Font License")
        lines += [f"{names}", f"  Used in: {use}", f"  Files: {folder}/ ({len(files)} files)",
                  f"  Licence: OFL-1.1, text [{texts.ref(text)}] below ({folder}/{lic})", ""]
    stray = unlisted_fonts()
    if stray:
        sys.exit("font files outside FONT_DIRS (add their folder and licence): " + ", ".join(stray))

    # Models and runtimes.
    lines += ["=" * 78, "READING MODELS AND ONNX RUNTIME", "",
              "\"core\": shipped in the package (MSIX, portable zip). \"download\": fetched on request,",
              "pinned by sha256 (crates/models/src/lib.rs).", ""]
    for m in models():
        if m["licence"] not in LICENCE_TEXTS:
            sys.exit(f"model {m['file']}: licence {m['licence']} has no text in LICENCE_TEXTS")
        if m["file"] not in MODEL_HOLDERS:
            sys.exit(f"model {m['file']}: add its licence holder to MODEL_HOLDERS")
        n = texts.ref(read_text(os.path.join(ROOT, LICENCE_TEXTS[m["licence"]])))
        where = ("core" if m["core"] else "download") + (f", {m['os']} only" if m["os"] else "")
        lines += [f"{m['file']} ({m['name']}; {where})", f"  By: {MODEL_HOLDERS[m['file']]}",
                  f"  Source: {m['url']}", f"  Licence: {m['licence']}, text [{n}] below", ""]

    # PDFium.
    lines += ["=" * 78, "PDFIUM", "",
              f"pdfium.dll: PDFium, binary build bblanchon/pdfium-binaries {pdfium_release()}",
              "  Source: https://github.com/bblanchon/pdfium-binaries, https://pdfium.googlesource.com/pdfium",
              "  Licence: BSD-3-Clause and Apache-2.0 (PDFium), plus the libraries bundled in it",
              "  (FreeType, libjpeg-turbo/IJG, zlib, libpng, lcms, OpenJPEG, ICU, abseil and others).",
              "  Their full texts ship from that build in licenses/pdfium/ next to this file.", ""]

    # Other bundled assets.
    lines += ["=" * 78, "OTHER", ""]
    for name, spdx, holder, url, use in OTHER:
        lines += [name, f"  Used in: {use}", f"  By: {holder}", f"  Source: {url}", f"  Licence: {spdx}", ""]

    # Crates.
    lines += ["=" * 78, f"RUST CRATES ({len(crates)}, compiled into the binaries, target {TARGET})", ""]
    for (name, version), p in sorted(crates.items()):
        lines.append(f"  {name} {version} — {p.get('license') or 'see licence file'}")
    for (name, version), p in sorted(crates.items()):
        lines += ["", "-" * 78, f"{name} {version}", f"Licence: {p.get('license') or 'see below'}",
                  f"In: {', '.join(sorted(used_by[(name, version)]))}"]
        if p.get("repository"):
            lines.append(f"Source: {p['repository']}")
        files = license_texts(p)
        if not files:
            lines.append("(The crate ships no licence file; the licence named above applies.)")
        for fname, text in files:
            lines.append(f"{fname}: text [{texts.ref(text)}] below")

    for i, text in enumerate(texts.texts, 1):
        lines += ["", "#" * 78, f"[{i}]", "", text]
    return "\n".join(lines) + "\n"


def unlisted_fonts():
    """Font files in the repository outside FONT_DIRS (tests and bench data excepted)."""
    listed = {os.path.normpath(d) for d, *_ in FONT_DIRS}
    skip = {".git", "target", "node_modules", "bench", "tests"}
    out = []
    for dirpath, dirnames, filenames in os.walk(ROOT):
        dirnames[:] = [d for d in dirnames if d not in skip and not d.startswith(".")]
        rel = os.path.normpath(os.path.relpath(dirpath, ROOT))
        for f in filenames:
            if re.search(r"\.(woff2?|ttf|otf)$", f, re.I) and rel not in listed:
                out.append(os.path.join(rel, f).replace(os.sep, "/"))
    return sorted(out)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--check", action="store_true", help="fail if THIRD-PARTY-NOTICES.txt is out of date")
    args = ap.parse_args()
    text = render()
    if args.check:
        try:
            with open(OUT, encoding="utf-8") as f:
                current = f.read()
        except FileNotFoundError:
            current = ""
        if current != text:
            sys.exit("THIRD-PARTY-NOTICES.txt is out of date: run python3 packaging/make_notices.py")
        print("THIRD-PARTY-NOTICES.txt is current")
        return
    with open(OUT, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    print(f"wrote {OUT} ({len(text) // 1024} KB)")


if __name__ == "__main__":
    main()
