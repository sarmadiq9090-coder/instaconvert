"""Arm C ablation verdict (ARM_C.md §5, pre-registered 2026-11-10): compares arm C with arm A on dev sets only.
Criteria: devf2 pooled CER per script improves >= 10% relative (C vs A); no family on devf2 or devf worsens by more
than max(1 pp, 2 SE) in CER (SE from a paired per-line bootstrap). Also reports r6w (the start point) and
realdev. Writes OUT.json with every number.

usage: python bench/train/ablation_verdict.py OUT.json --r6w R6W.onnx --a ARMA.onnx --c ARMC.onnx
"""
import argparse, json, random, sys, pathlib

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
import gate_v3 as V  # noqa: E402
import metrics_v3 as M  # noqa: E402
from synth.order import visual  # noqa: E402

SETS = [("/home/user/ic-models/data/v3", "devf2"), ("/home/user/ic-models/data/v3", "devf"), ("/home/user/ic-models/real/lines3", "realdev")]


def per_line(rows, reads):
    out = {}
    for r in rows:
        g, p = visual(r["text"]), reads[r["id"]]["vis"]
        out[r["id"]] = (M.lev(p, g), len(g))
    return out


def cer(ids, pl):
    e = sum(pl[i][0] for i in ids); n = sum(pl[i][1] for i in ids)
    return e / max(1, n)


def boot_se(ids, pa, pc, n=400, seed=0):
    rng = random.Random(seed); ids = list(ids); d = []
    for _ in range(n):
        s = [rng.choice(ids) for _ in ids]
        d.append(cer(s, pc) - cer(s, pa))
    m = sum(d) / len(d)
    return (sum((x - m) ** 2 for x in d) / (len(d) - 1)) ** 0.5


def main():
    ap = argparse.ArgumentParser(); ap.add_argument("out")
    ap.add_argument("--r6w"); ap.add_argument("--a"); ap.add_argument("--c")
    ap.add_argument("--cache", default="/home/user/ic-models/reads")
    a = ap.parse_args()
    models = {"r6w": a.r6w, "A": a.a, "C": a.c}
    res = {"models": {k: V.sha_file(v) for k, v in models.items()}, "sets": {}, "criteria": {}}
    passed = True
    for d, s in SETS:
        rows = V.load_rows(d, s)
        reads = {k: V.reads_single(f, d, s, 4, a.cache) for k, f in models.items()}
        pl = {k: per_line(rows, reads[k]) for k in models}
        S = res["sets"][s] = {"metrics": {k: M.metrics(rows, reads[k]) for k in models}, "families": {}}
        if s in ("devf2", "devf"):
            for L in ("ar", "en"):
                ids = [r["id"] for r in rows if r["lang"] == L]
                ca, cc = cer(ids, pl["A"]), cer(ids, pl["C"])
                S[f"pooled_{L}"] = {"cer_r6w": round(cer(ids, pl["r6w"]), 5), "cer_A": round(ca, 5), "cer_C": round(cc, 5),
                                    "rel_change_C_vs_A": round((cc - ca) / ca, 4) if ca else None}
            for fam in sorted({(r["lang"], r["doc_type"]) for r in rows}):
                ids = [r["id"] for r in rows if (r["lang"], r["doc_type"]) == fam]
                ca, cc = cer(ids, pl["A"]), cer(ids, pl["C"])
                se = boot_se(ids, pl["A"], pl["C"])
                tol = max(0.01, 2 * se)
                worse = (cc - ca) > tol
                passed &= not worse
                S["families"]["/".join(fam)] = {"n": len(ids), "cer_A": round(ca, 5), "cer_C": round(cc, 5),
                                                "diff": round(cc - ca, 5), "tol": round(tol, 5), "worse": worse}
    for L in ("ar", "en"):
        rc = res["sets"]["devf2"][f"pooled_{L}"]["rel_change_C_vs_A"]
        ok = rc is not None and rc <= -0.10
        res["criteria"][f"devf2_cer_{L}_-10pct"] = {"rel_change": rc, "pass": ok}
        passed &= ok
    res["criteria"]["no_family_worse"] = all(not f["worse"] for s in ("devf2", "devf") for f in res["sets"][s]["families"].values())
    res["verdict"] = "C wins" if passed else "C does not meet the pre-registered criteria"
    json.dump(res, open(a.out, "w"), ensure_ascii=False, indent=1)
    print(json.dumps({"criteria": res["criteria"], "verdict": res["verdict"],
                      "pooled": {s: {k: v for k, v in res["sets"][s].items() if k.startswith("pooled")} for s in ("devf2", "devf")}}, ensure_ascii=False, indent=1))
    for s in ("devf2", "devf"):
        for k, f in res["sets"][s]["families"].items():
            print(s, k, f)
    print("realdev", {k: {L: (v[L]["exact"], v[L]["cer"]) for L in ("ar", "en")} for k, v in res["sets"]["realdev"]["metrics"].items()})


if __name__ == "__main__":
    main()
