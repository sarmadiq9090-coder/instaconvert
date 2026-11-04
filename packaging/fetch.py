"""Fetch the pinned third-party binaries into a folder, verifying sha256.
usage: python packaging/fetch.py <windows|linux> <out_dir>"""
import hashlib, io, sys, tarfile, tomllib, urllib.request, pathlib, shutil

plat, out = sys.argv[1], pathlib.Path(sys.argv[2])
pins = tomllib.loads(pathlib.Path(__file__).with_name("pins.toml").read_text())
out.mkdir(parents=True, exist_ok=True)
p = pins["pdfium"]
data = urllib.request.urlopen(p[f"url_{plat}"], timeout=120).read()
got = hashlib.sha256(data).hexdigest()
if got != p[f"sha256_{plat}"]:
    sys.exit(f"pdfium sha256 mismatch: {got}")
with tarfile.open(fileobj=io.BytesIO(data)) as t:
    name = "bin/pdfium.dll" if plat == "windows" else "lib/libpdfium.so"
    (out / pathlib.Path(name).name).write_bytes(t.extractfile(name).read())
    lic = out / "licenses" / "pdfium"
    lic.mkdir(parents=True, exist_ok=True)
    for m in t.getmembers():
        if m.isfile() and (m.name.startswith("licenses/") or m.name == "LICENSE"):
            (lic / pathlib.Path(m.name).name).write_bytes(t.extractfile(m).read())
print(f"pdfium {p['release']} ok -> {out}")
