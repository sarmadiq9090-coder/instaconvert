#!/usr/bin/env python3
"""Lay out the MSIX package folder for makeappx (.github/workflows/msix.yml).

    python3 packaging/msix/make_layout.py --exe EXE --shell DLL --pdfium DIR --out OUT [--version 0.1.0] [--arch x64]

OUT/<arch>/ gets instaconvert.exe (the STORE build: no updater),
instaconvert-worker.exe (the GUI-free sandboxed worker),
instaconvert-shell.dll (Explorer menu), pdfium.dll + licences, Assets/ and an
AppxManifest.xml filled from identity.json, Cargo.toml's version and the CPU.
OUT/identity.txt says which identity was used. While identity.json still has
a TODO, the `test` identity (FastKiwi.InstaConvert.Test) is used and the run
says so. From InstaFind's make_layout.py.
"""
import argparse
import json
import os
import re
import shutil
import sys
from xml.sax.saxutils import escape

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
FIELDS = ("name", "publisher", "publisherDisplayName", "displayName")
ARCHS = ("x64", "x86", "arm64")


def cargo_version():
    with open(os.path.join(ROOT, "Cargo.toml"), encoding="utf-8") as f:
        return re.search(r'^version\s*=\s*"([^"]+)"', f.read(), re.M).group(1)


def msix_version(v, build=0):
    """0.9.1 -> 0.9.1.0 (the Store keeps the 4th part; tests use it for upgrades)."""
    v = v.split("-")[0]
    parts = v.split(".")
    if not 1 <= len(parts) <= 3 or not all(p.isdigit() and int(p) <= 65535 for p in parts):
        raise ValueError(f"version {v!r} is not X.Y.Z with numbers up to 65535")
    parts = parts + ["0"] * (3 - len(parts))
    return ".".join(parts + [str(build)])


def check_identity(ident):
    if not re.fullmatch(r"[A-Za-z0-9.-]{3,50}", ident["name"]):
        raise ValueError(f"identity name {ident['name']!r}: 3-50 letters, digits, '.' or '-'")
    if not re.fullmatch(r"CN=[^,]+(,\s*[A-Z]+=[^,]+)*", ident["publisher"]):
        raise ValueError(f"publisher {ident['publisher']!r} must look like CN=...")
    for k in ("publisherDisplayName", "displayName"):
        if not ident[k].strip() or len(ident[k]) > 256:
            raise ValueError(f"{k} must be 1-256 characters")


def pick_identity(path):
    """(identity, is_test)."""
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    real = {k: data.get(k, "") for k in FIELDS}
    if any("TODO" in v or not v for v in real.values()):
        test = {k: data["test"][k] for k in FIELDS}
        check_identity(test)
        return test, True
    check_identity(real)
    return real, False


def fill(template, values):
    out = template
    for k, v in values.items():
        out = out.replace("{{" + k + "}}", escape(v, {'"': "&quot;"}))
    left = re.findall(r"\{\{[A-Z_]+\}\}", out)
    if left:
        raise ValueError(f"unfilled placeholders: {left}")
    return out


def is_pe(path):
    with open(path, "rb") as f:
        return f.read(2) == b"MZ"


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--exe", required=True, help="the Store build of instaconvert.exe")
    ap.add_argument("--worker", required=True, help="instaconvert-worker.exe (crates/worker-bin)")
    ap.add_argument("--shell", required=True, help="instaconvert_shell.dll (packaging/shell-ext)")
    ap.add_argument("--pdfium", required=True, help="folder with pdfium.dll and licenses/pdfium (packaging/fetch.py)")
    ap.add_argument("--out", required=True)
    ap.add_argument("--version", default=None, help="X.Y.Z (default: Cargo.toml)")
    ap.add_argument("--build", type=int, default=0, help="4th version part (CI upgrade test)")
    ap.add_argument("--arch", default="x64", choices=ARCHS)
    ap.add_argument("--identity", default=os.path.join(HERE, "identity.json"))
    args = ap.parse_args(argv)

    version = msix_version((args.version or cargo_version()).lstrip("v"), args.build)
    ident, is_test = pick_identity(args.identity)
    with open(os.path.join(HERE, "AppxManifest.xml"), encoding="utf-8") as f:
        template = f.read()
    for p in (args.exe, args.worker, args.shell, os.path.join(args.pdfium, "pdfium.dll")):
        if not os.path.isfile(p) or not is_pe(p):
            sys.exit(f"{p} is missing or not a Windows binary")

    dest = os.path.join(args.out, args.arch)
    shutil.rmtree(dest, ignore_errors=True)
    shutil.copytree(os.path.join(HERE, "Assets"), os.path.join(dest, "Assets"))
    shutil.copyfile(args.exe, os.path.join(dest, "instaconvert.exe"))
    shutil.copyfile(args.worker, os.path.join(dest, "instaconvert-worker.exe"))
    shutil.copyfile(args.shell, os.path.join(dest, "instaconvert-shell.dll"))
    shutil.copyfile(os.path.join(args.pdfium, "pdfium.dll"), os.path.join(dest, "pdfium.dll"))
    lic = os.path.join(dest, "licenses")
    os.makedirs(lic, exist_ok=True)
    if os.path.isdir(os.path.join(args.pdfium, "licenses", "pdfium")):
        shutil.copytree(os.path.join(args.pdfium, "licenses", "pdfium"), os.path.join(lic, "pdfium"))
    for f in ("LICENSE", "NOTICE", "NOTICES.md", "TRADEMARKS.md"):
        if os.path.isfile(os.path.join(ROOT, f)):
            shutil.copyfile(os.path.join(ROOT, f), os.path.join(lic, f))
    manifest = fill(template, {
        "IDENTITY_NAME": ident["name"],
        "PUBLISHER": ident["publisher"],
        "PUBLISHER_DISPLAY_NAME": ident["publisherDisplayName"],
        "DISPLAY_NAME": ident["displayName"],
        "VERSION": version,
        "ARCH": args.arch,
    })
    with open(os.path.join(dest, "AppxManifest.xml"), "w", encoding="utf-8", newline="\r\n") as f:
        f.write(manifest)
    with open(os.path.join(args.out, "identity.txt"), "w", encoding="utf-8") as f:
        f.write(f"version={version}\narchs={args.arch}\ntest={'true' if is_test else 'false'}\n"
                f"name={ident['name']}\npublisher={ident['publisher']}\n")
    kind = "TEST identity (identity.json has a TODO; the Store will refuse this package)" if is_test else "Partner Center identity"
    print(f"MSIX layout {args.arch}, version {version}, {kind}: {ident['name']} / {ident['publisher']}")
    if is_test:
        print("::warning::identity.json still has a TODO: built with the TEST identity, not for upload.")


if __name__ == "__main__":
    main()
