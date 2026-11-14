"""INDIC_APP_V5 (bench/train/INDIC_APP_V5.md): sealed app-level set A for the Arabic-Indic number readers.

usage:
  python bench/train/indic_app_v5.py make OUT_DIR [--n 8000]     # writes OUT_DIR/set_a/{labels.jsonl,img/}
Set A is rendered once, sealed by its set_manifest.py sha256, and never used for tuning. Windows fonts are read in place
from C:\\Windows\\Fonts (local evaluation only: never copied, never trained on, crops never uploaded).
"""
import argparse, hashlib, json, os, pathlib, random, re, sys
from decimal import Decimal

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
SEED_BASE = 28_000_000                      # fresh range (indic_crnn.py uses 20e6..27e6)
HARD_EVERY, HARD_PER = 40, 3                # crops i with i % 40 < 3 are hard pairs: 600 of 8,000
MANIFEST = HERE / "indic_app_v5_fonts.json"


def fonts():
    import fonts as F
    m = json.loads(MANIFEST.read_text(encoding="utf-8"))
    out = []
    for f in m["fonts"]:
        p = pathlib.Path(f["path"]) if f["source"] == "windows" else F.FONT_DIR / f["path"]
        if hashlib.sha256(p.read_bytes()).hexdigest() != f["sha256"]:
            sys.exit(f"font sha256 mismatch: {p}")
        out.append(dict(f, abs=str(p)))
    return out


def family_of(t):
    """V2's families (indic_crnn.scores): date / grouped / decimal / other."""
    return "date" if "/" in t or t.count("-") == 2 else "grouped" if "," in t else "decimal" if "." in t else "other"


def truth_of(t, kind):
    """Canonical truth: amount = decimal string, date = ISO yyyy-mm-dd, serial = integer string."""
    if kind == "date":
        a = re.split(r"[/-]", t)
        y, m, d = (a[0], a[1], a[2]) if len(a[0]) == 4 else (a[2], a[1], a[0])
        return f"{int(y):04d}-{int(m):02d}-{int(d):02d}"
    if kind == "serial":
        return str(int(t))
    return str(Decimal(t.replace(",", "")))


def currency(rng, t):
    """Amount currency by printed decimals: 3 -> IQD or KWD, 2 -> USD, 0 -> IQD or USD."""
    d = len(t.split(".")[1]) if "." in t else 0
    return rng.choice(["IQD", "KWD"]) if d == 3 else "USD" if d == 2 else rng.choice(["IQD", "USD"])


def make(out, n):
    import indic_crnn as IC
    from synth.render import render_line
    from PIL import Image
    fs = fonts()
    fams = sorted({f["family"] for f in fs})
    root = pathlib.Path(out) / "set_a"; (root / "img").mkdir(parents=True, exist_ok=False)
    with open(root / "labels.jsonl", "w", encoding="utf-8", newline="\n") as fo:
        for i in range(n):
            rng = random.Random(SEED_BASE * 7 + i * 7919 + 17)
            if i % HARD_EVERY < HARD_PER:   # hard pair: N,NNN vs N.NNN with the same digits, currency labelled
                cur = rng.choice(["IQD", "USD", "KWD"])
                a, b = rng.randint(1, 999), "".join(rng.choice("0123456789") for _ in range(3))
                thousands = cur == "USD" or rng.random() < 0.5   # a 3-decimal USD amount is not a real value
                t, stratum = (f"{a},{b}" if thousands else f"{a}.{b}"), "hardpair"
                kind = "amount"
            else:
                t = IC.sample_text(rng); stratum = family_of(t)
                kind = "date" if stratum == "date" else "serial" if stratum == "other" and not t.startswith("-") else "amount"
                cur = currency(rng, t) if kind == "amount" else None
            seps = "," in t or "." in t
            cand_f = sorted({f["family"] for f in fs if f["seps_ok"] or not seps})
            fam = rng.choice(cand_f)
            f = rng.choice([x for x in fs if x["family"] == fam and (x["seps_ok"] or not seps)])
            text = IC.to_indic(t)
            arr, meta = render_line(text, f["abs"], rng, lang="ar", hard=1.0)
            sid = f"app5-{i:07d}"
            Image.fromarray(arr).save(root / "img" / f"{sid}.png", compress_level=3)
            fo.write(json.dumps({"id": sid, "text": text, "western": t, "kind": kind, "cur": cur, "indic": True,
                                 "truth": truth_of(t, kind), "stratum": stratum, "family": fam, "font": f["file"],
                                 "source": f["source"], "iou_stratum": f["iou_stratum"] if seps else None,
                                 "occluded": meta["occluded"], "stamp": meta["stamp"], "signature": meta["signature"]},
                                ensure_ascii=False) + "\n")
    print("set_a", n, "crops in", root, "families", len(fams))


def main():
    ap = argparse.ArgumentParser(); sp = ap.add_subparsers(dest="cmd", required=True)
    p = sp.add_parser("make"); p.add_argument("out"); p.add_argument("--n", type=int, default=8000)
    a = ap.parse_args()
    if a.cmd == "make":
        make(a.out, a.n)


if __name__ == "__main__":
    main()
