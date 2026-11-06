#!/usr/bin/env python3
"""Write the licence texts of the Rust crates compiled into the Windows binaries.

    python packaging/third_party_notices.py [--check]

Every text is the crate's own file, from the package in the local cargo registry, so nothing is
written from memory. A crate whose package has no licence file of its own is listed as such, with
what its manifest declares; no text is put in its place. `--check` fails if the committed file differs.
Crates come from `cargo tree -e normal` for instaconvert.exe, instaconvert-worker.exe and the
Explorer menu DLL (its own workspace), so the list is what these link, default features on; the
Store build leaves some of them out.
"""
import json
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "packaging", "msix", "licenses", "ThirdPartyNotices-crates.txt")
TARGET = "x86_64-pc-windows-msvc"
WORKSPACES = (
    (os.path.join(ROOT, "Cargo.toml"), ["-p", "app", "-p", "worker-bin"]),
    (os.path.join(ROOT, "packaging", "shell-ext", "Cargo.toml"), []),
)
NAMES = re.compile(r"^(licen[cs]e|copying|notice|unlicense|copyright)([-._].*)?$", re.I)
LICENCE_DIRS = ("licenses", "license", "licences", "LICENSES")
# Top folders of a package that never reach a binary.
NOT_SHIPPED = {"tests", "examples", "benches", "fuzz", "scripts", "target", ".git"}
RULE = "-" * 78


def cargo(*args):
    r = subprocess.run(["cargo", *args], cwd=ROOT, capture_output=True, encoding="utf-8")
    if r.returncode != 0:
        sys.exit(f"cargo {' '.join(args)} failed:\n{r.stderr}")
    return r.stdout


def linked(manifest, packages):
    """(name, version) of each non-local crate these packages link."""
    out = cargo("tree", "--offline", "--manifest-path", manifest, "-e", "normal", "--target", TARGET, *packages, "--prefix", "none", "-f", "{p}")
    found = set()
    for line in out.splitlines():
        parts = line.split()
        if len(parts) >= 2 and parts[1].startswith("v") and "(" not in line.replace("(proc-macro)", "").replace("(*)", ""):
            found.add((parts[0], parts[1][1:]))
    return found


def read(path):
    with open(path, "rb") as f:
        raw = f.read()
    try:
        text = raw.decode("utf-8-sig")
    except UnicodeDecodeError:
        text = raw.decode("latin-1")
    return text.replace("\r\n", "\n").replace("\r", "\n").strip() + "\n"


def licence_files(pkg):
    """(folder, the crate's own licence files, licence files deeper in it), names relative to it.
    A deeper one covers something the crate carries (a vendored file, a data folder), not the crate."""
    root = os.path.dirname(pkg["manifest_path"])
    own, deeper = [], []
    for here, dirs, names in os.walk(root):
        rel = os.path.relpath(here, root).replace(os.sep, "/")
        if rel == ".":
            dirs[:] = [d for d in dirs if d not in NOT_SHIPPED]
        for f in names:
            path = f if rel == "." else f"{rel}/{f}"
            if rel in LICENCE_DIRS or (rel == "." and NAMES.match(f)):
                own.append(path)
            elif NAMES.match(f):
                deeper.append(path)
    if pkg.get("license_file"):
        own.append(os.path.relpath(pkg["license_file"], root).replace(os.sep, "/"))
    return root, sorted(set(own)), sorted(deeper)


def render():
    packages = {}
    for manifest, selected in WORKSPACES:
        wanted = linked(manifest, selected)
        meta = json.loads(cargo("metadata", "--offline", "--format-version", "1", "--filter-platform", TARGET, "--manifest-path", manifest))
        for p in meta["packages"]:
            if p["source"] and (p["name"], p["version"]) in wanted:
                packages[(p["name"], p["version"])] = p
    crates, texts, missing = [], {}, []
    for key in sorted(packages):
        p = packages[key]
        root, own, deeper = licence_files(p)
        declared = p.get("license") or "(no licence named in its manifest)"
        if not own:
            missing.append(f"{p['name']} {p['version']}: declares {declared}; {p.get('repository') or 'no repository named'}")

        def ref(f):
            text = read(os.path.join(root, f))
            # The same words in another layout are the same text: one copy, listed for each crate.
            return texts.setdefault(" ".join(text.split()), {"text": text, "n": len(texts) + 1})["n"]

        refs = [f"[{n}]" for n in sorted({ref(f) for f in own})] + [f"[{ref(f)}] for {f}" for f in deeper]
        if refs:
            crates.append(f"{p['name']} {p['version']} ({declared}): " + ", ".join(refs))
    out = [
        "Third-party notices: Rust crates compiled into InstaConvert",
        "",
        "Written by packaging/third_party_notices.py from each crate's own package.",
        "Other components are listed in NOTICES.md.",
        "",
        RULE,
        "Crates whose package has no licence file of its own (the text is not included here)",
        RULE,
        *missing,
        "",
        RULE,
        "Crates, with the texts below that came from their package",
        RULE,
        *crates,
    ]
    for e in sorted(texts.values(), key=lambda e: e["n"]):
        out += ["", RULE, f"[{e['n']}]", RULE, e["text"].rstrip("\n")]
    return "\n".join(out) + "\n", len(crates), len(texts), missing


def main():
    text, crates, n, missing = render()
    print(f"{crates} crates with licence files, {n} distinct texts, {len(missing)} crates with none of their own")
    for m in missing:
        print(f"  no licence file: {m}")
    if "--check" in sys.argv[1:]:
        old = read(OUT) if os.path.isfile(OUT) else ""
        if old.strip() != text.strip():
            sys.exit("ThirdPartyNotices-crates.txt is out of date: run python packaging/third_party_notices.py")
        return
    with open(OUT, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)


if __name__ == "__main__":
    main()
