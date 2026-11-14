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


# ---------------------------------------------------------------- scoring (definitions of INDIC_APP_V5.md)
IND = "٠١٢٣٤٥٦٧٨٩"


def correct(v, truth, kind):
    """The typed value equals the truth: amounts numerically, dates by ISO, serials as integers."""
    if not v:
        return False
    try:
        if kind == "amount":
            return v.get("t") == "money" and Decimal(v["minor"]) / (Decimal(10) ** int(v["scale"])) == Decimal(truth)
        if kind == "date":
            return v.get("iso") == truth
        return int(v.get("v")) == int(truth)
    except Exception:
        return False


def to_west(s):
    return "".join(str(IND.index(c)) if c in IND else {"٬": ",", "٫": "."}.get(c, c) for c in (s or ""))


def seps_swapped(gt, raw):
    """Positions where the read has the other separator at the same place (same length, digits aside)."""
    g, r = to_west(gt), to_west(raw)
    if len(g) != len(r):
        return []
    return [i for i, (a, b) in enumerate(zip(g, r)) if a in ",." and b in ",." and a != b]


def year_lost(gt, raw):
    """V3's corrected rule on one date cell: 4-digit years absent from the read whose 3-digit one-deletion is present."""
    g, r = to_west(gt), to_west(raw)
    toks = re.split(r"[/-]", r)
    n = 0
    for y in [x for x in re.split(r"[/-]", g) if len(x) == 4]:
        if y not in toks and any(y[:i] + y[i + 1:] in toks for i in range(4)):
            n += 1
    return n


def mcnemar(b, c):
    """Exact two-sided McNemar p (binomial on the discordant pairs)."""
    from scipy.stats import binom
    n = b + c
    return 1.0 if n == 0 else min(1.0, 2 * binom.cdf(min(b, c), n, 0.5))


def outcomes(labels, run):
    out = {}
    for l in labels:
        h = run[l["id"]]
        ok = correct(h.get("value"), l["truth"], l["kind"])
        acc = bool(h.get("accepted"))
        out[l["id"]] = {"accepted": acc, "correct": ok, "silent": acc and not ok, "auto": acc and ok, "flagged": not acc,
                        "false_alarm": (not acc) and ok, "empty_shown": not (h.get("shown") or "").strip(),
                        "guard": any(f.get("reason") == "sep_hard_pair" for f in h.get("flags", [])),
                        "ia": (h.get("indic_a") or {}).get("raw", ""), "ib": (h.get("indic_b") or {}).get("raw", "")}
    return out


def strata(l):
    s = {"all": "all", "family": l["family"], "source": l["source"], "stratum": l["stratum"], "kind": l["kind"],
         "occluded": str(l["occluded"])}
    if l["iou_stratum"]:
        s["iou"] = l["iou_stratum"]
    return s


def summary(labels, O):
    S = {}
    for l in labels:
        o = O[l["id"]]
        for dim, key in strata(l).items():
            d = S.setdefault(dim, {}).setdefault(key, {"n": 0, "accepted": 0, "silent": 0, "auto": 0, "flagged": 0, "false_alarm": 0,
                                                        "silent_empty_shown": 0, "guard_flags": 0})
            d["n"] += 1
            for k in ("accepted", "silent", "auto", "flagged", "false_alarm"):
                d[k] += o[k]
            d["silent_empty_shown"] += o["silent"] and o["empty_shown"]; d["guard_flags"] += o["guard"]
    for dim in S.values():
        for d in dim.values():
            d["auto_rate"] = round(d["auto"] / d["n"], 5); d["flag_rate"] = round(d["flagged"] / d["n"], 5)
    return S


def reader_level(labels, O):
    sw = jsw = yl = yn = 0
    for l in labels:
        o = O[l["id"]]
        a, b = seps_swapped(l["text"], o["ia"]), seps_swapped(l["text"], o["ib"])
        sw += len(a); jsw += len(set(a) & set(b))
        if l["kind"] == "date":
            yn += sum(1 for x in re.split(r"[/-]", l["western"]) if len(x) == 4); yl += year_lost(l["text"], o["ia"])
    nsep = sum(to_west(l["text"]).count(",") + to_west(l["text"]).count(".") for l in labels)
    return {"separators_in_truth": nsep, "indicA_swaps": sw, "joint_swaps_A_and_B": jsw, "years": yn, "indicA_year_lost_corrected": yl}


def score(a):
    labels = [json.loads(x) for x in open(pathlib.Path(a.set) / "labels.jsonl", encoding="utf-8")]
    load = lambda p: {j["id"]: j for j in (json.loads(x) for x in open(p, encoding="utf-8"))}
    v1, v4 = load(a.v1), load(a.v4)
    assert len(v1) == len(v4) == len(labels) and not any("error" in j for j in list(v1.values()) + list(v4.values()))
    runs = {"v1": v1, "v4-all": v4, "v4-dates": {l["id"]: (v4 if l["kind"] == "date" else v1)[l["id"]] for l in labels}}
    if a.v1_shipped:
        runs["v1-shipped-templates (report only)"] = load(a.v1_shipped)
    O = {k: outcomes(labels, r) for k, r in runs.items()}
    res = {"pre_registration": "bench/train/INDIC_APP_V5.md", "set_a_manifest_sha256": a.set_sha, "n": len(labels),
           "runs": {k: summary(labels, o) for k, o in O.items()}, "reader_level": {k: reader_level(labels, o) for k, o in O.items()},
           "bars": {}}
    base = O["v1"]; S1 = res["runs"]["v1"]
    for c in ("v4-all", "v4-dates"):
        o, S = O[c], res["runs"][c]
        allc = S["all"]["all"]
        b1 = allc["silent"] == 0 and allc["accepted"] >= 3000 and S["stratum"].get("hardpair", {}).get("silent", 0) == 0
        bb = sum(o[i]["auto"] and not base[i]["auto"] for i in o); cc = sum(base[i]["auto"] and not o[i]["auto"] for i in o)
        p = mcnemar(bb, cc); gain = allc["auto_rate"] - S1["all"]["all"]["auto_rate"]
        b2 = gain >= 0.10 and p < 0.01 and bb > cc
        lower = [f"{dim}:{k}" for dim in ("family", "source", "iou") for k, d in S[dim].items() if d["auto_rate"] < S1[dim][k]["auto_rate"]]
        if S["stratum"]["hardpair"]["auto_rate"] < S1["stratum"]["hardpair"]["auto_rate"]:
            lower.append("stratum:hardpair")
        res["bars"][c] = {"1_zero_silent": {"silent": allc["silent"], "accepted": allc["accepted"], "hardpair_silent": S["stratum"]["hardpair"]["silent"], "pass": b1},
                          "2_auto_correct_gain": {"v1": S1["all"]["all"]["auto_rate"], "cand": allc["auto_rate"], "gain": round(gain, 5),
                                                  "mcnemar_b_cand_only": bb, "mcnemar_c_v1_only": cc, "p": p, "pass": b2},
                          "3_no_stratum_lower": {"lower": lower, "pass": not lower},
                          "pass_all": b1 and b2 and not lower}
    res["verdict"] = "v4-all" if res["bars"]["v4-all"]["pass_all"] else "v4-dates" if res["bars"]["v4-dates"]["pass_all"] else "v1 stays"
    json.dump(res, open(a.out, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    print(json.dumps({"verdict": res["verdict"], "bars": res["bars"],
                      "all": {k: r["all"]["all"] for k, r in res["runs"].items()}, "reader_level": res["reader_level"]}, ensure_ascii=False, indent=1))


def main():
    ap = argparse.ArgumentParser(); sp = ap.add_subparsers(dest="cmd", required=True)
    p = sp.add_parser("make"); p.add_argument("out"); p.add_argument("--n", type=int, default=8000)
    p = sp.add_parser("score"); p.add_argument("set"); p.add_argument("set_sha"); p.add_argument("v1"); p.add_argument("v4"); p.add_argument("out")
    p.add_argument("--v1-shipped")
    a = ap.parse_args()
    if a.cmd == "make":
        make(a.out, a.n)
    else:
        score(a)


if __name__ == "__main__":
    main()
