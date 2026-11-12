"""Pre-registered (brain decision 2026-11-10 15:08Z) text-reader blend evaluation: WiSE blends of an anchor
(r6w) and a fine-tune (armC) at the given alphas, compared with the anchor on dev sets only.

Eligible if, vs the anchor: (1) no family on devf2 or devf worsens CER by more than max(1 pp, 2 SE) (paired
bootstrap); (2) pooled CER per script on devf2 and devf is not higher; (3) pooled CER per script on realscan and
realdev is not higher. Pick: eligible alpha with the largest mean relative CER gain on realscan + realdev
(ties -> lower alpha). Writes OUT.json.

usage: python bench/train/blend_text_eval.py ANCHOR.onnx FT.onnx OUT_DIR --alphas 0.3,0.5,0.7
"""
import argparse, json, pathlib, subprocess, sys

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
import gate_v3 as V  # noqa: E402
from ablation_verdict import per_line, cer, boot_se  # noqa: E402

SYN = [("/home/user/ic-models/data/v3", "devf2"), ("/home/user/ic-models/data/v3", "devf")]
REAL = [("/home/user/ic-models/realscan/dev", "realscan"), ("/home/user/ic-models/real/lines3", "realdev")]


def main():
    ap = argparse.ArgumentParser(); ap.add_argument("anchor"); ap.add_argument("ft"); ap.add_argument("out")
    ap.add_argument("--alphas", default="0.3,0.5,0.7"); ap.add_argument("--cache", default="/home/user/ic-models/reads")
    ap.add_argument("--ref", help="model the criteria compare to (default: the blending anchor)")
    ap.add_argument("--exclude", help="JSON list of ids left out of every criterion (e.g. the epoch-selection subset)")
    a = ap.parse_args()
    out = pathlib.Path(a.out); out.mkdir(parents=True, exist_ok=True)
    alphas = [float(x) for x in a.alphas.split(",")]
    models = {"anchor": a.ref or a.anchor}  # "anchor" = the comparison reference
    for al in alphas:
        m = out / f"blend_a{al}.onnx"
        if not m.exists():
            subprocess.run([sys.executable, str(HERE / "blend_onnx.py"), a.anchor, a.ft, str(al), str(m)], check=True)
        models[str(al)] = str(m)
    res = {"reference_sha256": V.sha_file(a.ref or a.anchor), "blend_anchor_sha256": V.sha_file(a.anchor), "ft_sha256": V.sha_file(a.ft), "alphas": {}}
    data = {}
    excl = set(json.load(open(a.exclude))) if a.exclude else set()
    res["excluded_ids"] = len(excl)
    for d, s in SYN + REAL:
        rows = [r for r in V.load_rows(d, s) if r["id"] not in excl]
        data[s] = (rows, {k: per_line(rows, V.reads_single(f, d, s, 4, a.cache)) for k, f in models.items()})
    for al in alphas:
        k = str(al); row = {"sha256": V.sha_file(models[k]), "pooled": {}, "families_worse": [], "eligible": True}
        gains = []
        for s, (rows, pl) in data.items():
            for L in ("ar", "en"):
                ids = [r["id"] for r in rows if r["lang"] == L]
                if not ids:
                    continue
                c0, c1 = cer(ids, pl["anchor"]), cer(ids, pl[k])
                row["pooled"][f"{s}/{L}"] = {"anchor": round(c0, 5), "blend": round(c1, 5), "rel": round((c1 - c0) / c0, 4) if c0 else None}
                if c1 > c0:
                    row["eligible"] = False
                if s in ("realscan", "realdev") and c0:
                    gains.append((c0 - c1) / c0)
            if s in ("devf2", "devf"):
                for fam in sorted({(r["lang"], r["doc_type"]) for r in rows}):
                    ids = [r["id"] for r in rows if (r["lang"], r["doc_type"]) == fam]
                    c0, c1 = cer(ids, pl["anchor"]), cer(ids, pl[k])
                    tol = max(0.01, 2 * boot_se(ids, pl["anchor"], pl[k]))
                    if c1 - c0 > tol:
                        row["families_worse"].append(f"{s}:{'/'.join(fam)}"); row["eligible"] = False
        row["mean_real_gain"] = round(sum(gains) / len(gains), 4) if gains else None
        res["alphas"][k] = row
        print(k, json.dumps(row, ensure_ascii=False), flush=True)
    el = [al for al in alphas if res["alphas"][str(al)]["eligible"]]
    best = max((res["alphas"][str(al)]["mean_real_gain"] for al in el), default=None)
    res["eligible"] = el
    res["selected"] = min((al for al in el if res["alphas"][str(al)]["mean_real_gain"] >= best - 1e-9), default=None) if el else None
    json.dump(res, open(out / "blend_text_eval.json", "w"), ensure_ascii=False, indent=1)
    print("eligible", el, "selected", res["selected"])


if __name__ == "__main__":
    main()
