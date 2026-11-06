#!/usr/bin/env python3
"""Write the release manifest the updater and the model store verify.

    python3 packaging/manifest.py --version 0.2.0 --dir dist/files --base-url URL --out dist/instaconvert-manifest.json

Every file under --dir (the portable app's files: instaconvert.exe, DLLs,
fonts/, licenses/) is listed with its sha256, size and URL (--base-url +
name; release assets are flat, so a file in a subfolder is uploaded as
"<folder>--<name>"). Models come from packaging/models.json (a list of
{id, path, sha256, size, url, licence, mode}); it is empty until the vision
module publishes models. The release workflow then signs the exact bytes
with minisign, trusted comment "instaconvert manifest v<version>"
(crates/platform/src/signed.rs). Stdlib only.
"""
import argparse
import hashlib
import json
import os
import re

HERE = os.path.dirname(os.path.abspath(__file__))
MODEL_EXT = (".onnx", ".safetensors", ".gguf", ".txt", ".json")


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def asset_name(rel):
    """Release assets are flat: fonts/a.ttf -> fonts--a.ttf."""
    return rel.replace("/", "--")


def allowed(rel):
    l = rel.lower()
    return l in ("instaconvert.exe", "instaconvert-worker.exe") or ("/" not in l and l.endswith(".dll")) or l.startswith("fonts/") or l.startswith("licenses/")


def build(version, root, base_url, models):
    if not re.fullmatch(r"\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?", version):
        raise SystemExit(f"bad version {version!r}")
    files = []
    for dirpath, _, names in os.walk(root):
        for n in sorted(names):
            full = os.path.join(dirpath, n)
            rel = os.path.relpath(full, root).replace(os.sep, "/")
            if not allowed(rel):
                print(f"skip {rel} (not an app file)")
                continue
            files.append({"path": rel, "sha256": sha256(full), "size": os.path.getsize(full), "url": base_url.rstrip("/") + "/" + asset_name(rel)})
    files.sort(key=lambda f: f["path"])
    for exe in ("instaconvert.exe", "instaconvert-worker.exe"):
        if not any(f["path"] == exe for f in files):
            raise SystemExit(f"no {exe} in --dir")
    for m in models:
        for k in ("id", "path", "sha256", "size", "url"):
            if k not in m:
                raise SystemExit(f"model {m.get('id')}: missing {k}")
        if not m["path"].lower().endswith(MODEL_EXT):
            raise SystemExit(f"model {m['id']}: only ONNX/safetensors/GGUF (never pickle)")
        if not m["url"].startswith("https://"):
            raise SystemExit(f"model {m['id']}: url must be https")
    return {"schema": "instaconvert/manifest@1", "app": "instaconvert", "version": version, "files": files, "models": models}


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--version", required=True)
    ap.add_argument("--dir", required=True)
    ap.add_argument("--base-url", required=True)
    ap.add_argument("--models", default=os.path.join(HERE, "models.json"))
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    models = json.load(open(a.models, encoding="utf-8")) if os.path.isfile(a.models) else []
    m = build(a.version, a.dir, a.base_url, models)
    with open(a.out, "w", encoding="utf-8", newline="\n") as f:
        json.dump(m, f, indent=1, ensure_ascii=False)
        f.write("\n")
    print(f"{a.out}: {len(m['files'])} files, {len(m['models'])} models, version {a.version}")


if __name__ == "__main__":
    main()
