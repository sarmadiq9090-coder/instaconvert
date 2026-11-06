"""Sealed set manifest (rules v3, rule 0): per crop "id sha256(png) sha256(label line)", and the
manifest's own sha256, which results JSON records. Writes DATA/SPLIT/manifest.tsv.
usage: python bench/train/set_manifest.py DATA_DIR SPLIT [SPLIT ...]"""
import hashlib, json, pathlib, sys


def manifest(d, split):
    root = pathlib.Path(d) / split
    lines = []
    for raw in open(root / "labels.jsonl", "rb"):
        r = json.loads(raw)
        png = hashlib.sha256((root / "img" / f"{r['id']}.png").read_bytes()).hexdigest()
        lines.append(f"{r['id']}\t{png}\t{hashlib.sha256(raw.rstrip(b'\n')).hexdigest()}\n")
    text = "".join(lines)
    (root / "manifest.tsv").write_text(text)
    return hashlib.sha256(text.encode()).hexdigest(), len(lines)


def crop_shas(d, split):
    """id -> sha256 of the crop PNG (from manifest.tsv, built if missing)."""
    p = pathlib.Path(d) / split / "manifest.tsv"
    if not p.exists():
        manifest(d, split)
    return {a: b for a, b, _ in (l.split("\t") for l in p.read_text().splitlines())}


def manifest_sha(d, split):
    p = pathlib.Path(d) / split / "manifest.tsv"
    if not p.exists():
        manifest(d, split)
    return hashlib.sha256(p.read_bytes()).hexdigest()


if __name__ == "__main__":
    for s in sys.argv[2:]:
        sha, n = manifest(sys.argv[1], s)
        print(f"{s}\t{n}\t{sha}")
