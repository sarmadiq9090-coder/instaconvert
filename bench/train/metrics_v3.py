"""Standard per-round metrics (STANDARD.md) from single-model reads (gate_v3.reads_single, cached):
per language: line exact, CER, WER, digit error rate (Western and Arabic-Indic separately, edit distance
on the digit subsequence / digits in truth) and ECE of the line confidence (10 equal-width bins).
Dev sets only (devf, realdev ...); never run it to tune on calibB or gateB.

usage: python bench/train/metrics_v3.py MODEL.onnx DATA SPLIT [--by doc_type] [--cache DIR] [--out OUT.json]
"""
import argparse, json, pathlib, sys

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
import gate_v3 as V  # noqa: E402
from synth.order import visual  # noqa: E402

WEST, INDIC = set("0123456789"), set("٠١٢٣٤٥٦٧٨٩")


def lev(a, b):
    if len(a) < len(b):
        a, b = b, a
    prev = list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        cur = [i]
        for j, y in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (x != y)))
        prev = cur
    return prev[-1]


def ece(pairs, bins=10):
    tot, n = 0.0, len(pairs)
    for b in range(bins):
        lo, hi = b / bins, (b + 1) / bins
        s = [(c, ok) for c, ok in pairs if lo <= c < hi or (b == bins - 1 and c == 1.0)]
        if s:
            tot += len(s) / n * abs(sum(ok for _, ok in s) / len(s) - sum(c for c, _ in s) / len(s))
    return tot


def metrics(rows, reads, by=None):
    out = {}
    groups = sorted({(r["lang"], r.get(by, "")) if by else (r["lang"], "") for r in rows})
    for L, grp in groups:
        rs = [r for r in rows if r["lang"] == L and (not by or r.get(by, "") == grp) and r["id"] in reads]
        ce = cn = we = wn = 0
        dig = {"western": [0, 0], "indic": [0, 0]}
        pairs = []
        for r in rs:
            g, p = visual(r["text"]), reads[r["id"]]["vis"]
            ce += lev(p, g); cn += len(g)
            gw, pw = g.split(), p.split()
            we += lev(pw, gw); wn += len(gw)
            for k, S in (("western", WEST), ("indic", INDIC)):
                gd = [ch for ch in g if ch in S]
                if gd:
                    dig[k][0] += lev([ch for ch in p if ch in S], gd); dig[k][1] += len(gd)
            pairs.append((float(reads[r["id"]]["conf"]), p == g))
        out[f"{L}/{grp}" if by else L] = {"n": len(rs), "exact": round(sum(ok for _, ok in pairs) / max(1, len(rs)), 4),
                  "cer": round(ce / max(1, cn), 5), "wer": round(we / max(1, wn), 5),
                  "digit_err_western": round(dig["western"][0] / dig["western"][1], 5) if dig["western"][1] else None,
                  "digit_err_indic": round(dig["indic"][0] / dig["indic"][1], 5) if dig["indic"][1] else None,
                  "digits_western": dig["western"][1], "digits_indic": dig["indic"][1],
                  "ece": round(ece(pairs), 4)}
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("model"); ap.add_argument("data"); ap.add_argument("split")
    ap.add_argument("--cache", default="/home/user/ic-models/reads"); ap.add_argument("--out")
    ap.add_argument("--by", help="also split by this label field, e.g. doc_type")
    a = ap.parse_args()
    if a.split.startswith(("calib", "gate")):
        sys.exit("metrics_v3 is for dev sets only")
    rows = V.load_rows(a.data, a.split)
    res = {"model_sha256": V.sha_file(a.model), "split": a.split, "metrics": metrics(rows, V.reads_single(a.model, a.data, a.split, 4, a.cache), a.by)}
    print(json.dumps(res, ensure_ascii=False, indent=1))
    if a.out:
        json.dump(res, open(a.out, "w"), ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
