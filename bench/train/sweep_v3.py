"""WiSE-FT alpha sweep on devf with the rules v3 §8 selection rule (declared before the sweep).

For each alpha in {0.3, 0.4, ..., 0.8}: blend base and fine-tune (blend_onnx.py), then on devf:
  - single reads (onnxruntime) of all devf lines;
  - deployed numeric reads (Rust harness, NumB = blend, NumA/Indic reused from the base run);
  - tau_class(single) and tau_class(deployed) fitted on calibB_s20k (the first 20,000 calibB crops; the
    final gate fits on all of calibB), the deployed one from a deployed harness run (sweep v2).
Keep alphas where, per language, devf deployed silent <= the baseline's and the devf false-alarm rate
<= cap - 1 pp, and both neighbours (in the grid) meet the same conditions (so 0.3 and 0.8 are never chosen). Choose the highest Arabic
exact on devf (single-configuration text); within 0.5 pp choose the lower alpha.

usage: python bench/train/sweep_v3.py BASE.onnx FT.onnx DATA OUT_DIR --base-devf-deployed BASE_DEVF.jsonl
"""
import argparse, json, os, pathlib, subprocess, sys

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
import gate_v3 as V  # noqa: E402

ALPHAS = [0.3, 0.4, 0.5, 0.6, 0.7, 0.8]
HARNESS = os.environ.get("IC_HARNESS", "/home/user/ic-models/deployed/target2/release/deployed-harness")


def calib_subset(d, n=20000):
    """calibB_s20k: the first n calibB crops (symlinks), built once."""
    src, dst = pathlib.Path(d) / "calibB", pathlib.Path(d) / "calibB_s20k"
    if not (dst / "labels.jsonl").exists():
        (dst / "img").mkdir(parents=True, exist_ok=True)
        lines = open(src / "labels.jsonl", encoding="utf-8").readlines()[:n]
        for line in lines:
            rid = json.loads(line)["id"]
            p = dst / "img" / f"{rid}.png"
            if not p.exists():
                p.symlink_to(src / "img" / f"{rid}.png")
        open(dst / "labels.jsonl", "w", encoding="utf-8").writelines(lines)
    return "calibB_s20k"


def evaluate(model, d, deployed_jsonl, cache, threads, deployed_calib=None):
    cal = calib_subset(d)
    rows_c, rows_d = V.load_rows(d, cal), V.load_rows(d, "devf")
    tau_s = V.fit_tau(V.numeric_items_single(rows_c, V.reads_single(model, d, cal, threads, cache)))
    rd = V.reads_single(model, d, "devf", threads, cache)
    items_d = V.numeric_items_deployed(rows_d, deployed_jsonl)
    # sweep v2: tau_class(deployed) fitted on calibB_s20k IN the deployed configuration (rule 3), as the
    # gate does on all of calibB; v1 used only the rule-3 fallback (the single tau), which inverted the
    # false-alarm comparison (devf showed the r1 blend raising false alarms; gateB voting showed it lowering them)
    tau_d = V.fit_tau(V.numeric_items_deployed(rows_c, deployed_calib), fallback=tau_s) if deployed_calib else V.fit_tau([], fallback=tau_s)
    md, _ = V.numeric_metrics(items_d, tau_d)
    ms, _ = V.numeric_metrics(V.numeric_items_single(rows_d, rd), tau_s)
    tm, _ = V.text_metrics(rows_d, rd)
    return dict(tau_s=tau_s, items_d=items_d, tau_d=tau_d, deployed=md, single=ms, text=tm)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("base"); ap.add_argument("ft"); ap.add_argument("data"); ap.add_argument("out")
    ap.add_argument("--base-devf-deployed", required=True, help="deployed devf run of the BASELINE model")
    ap.add_argument("--base-calib-deployed", default="/home/user/ic-models/deployed/runs/base_calibB.jsonl",
                    help="deployed calibB run of the BASELINE model")
    ap.add_argument("--baseline", help="model the conditions compare to (default: BASE, the blend anchor)")
    ap.add_argument("--threads", type=int, default=3); ap.add_argument("--cache", default="/home/user/ic-models/reads")
    ap.add_argument("--alphas", default=",".join(map(str, ALPHAS)))
    a = ap.parse_args()
    out = pathlib.Path(a.out); out.mkdir(parents=True, exist_ok=True)
    alphas = [float(x) for x in a.alphas.split(",")]
    baseline = a.baseline or a.base
    cal = calib_subset(a.data)
    keep = {json.loads(l)["id"] for l in open(f"{a.data}/{cal}/labels.jsonl", encoding="utf-8")}
    base_cal = out / "baseline.calibB_s20k.deployed.jsonl"
    if not base_cal.exists():  # the baseline's deployed calibB run, restricted to the subset (same order)
        with open(base_cal, "w", encoding="utf-8") as fo:
            for line in open(a.base_calib_deployed, encoding="utf-8"):
                if json.loads(line)["id"] in keep:
                    fo.write(line)
    base = evaluate(baseline, a.data, a.base_devf_deployed, a.cache, a.threads, str(base_cal))
    res = {"anchor": {"sha256": V.sha_file(a.base)}, "baseline": {"sha256": V.sha_file(baseline)},
           "ft": {"sha256": V.sha_file(a.ft)}, "alphas": {},
           "devf_manifest": V.SM.manifest_sha(a.data, "devf")}
    ok = {}
    for al in alphas:
        m = out / f"blend_a{al}.onnx"
        subprocess.run([sys.executable, str(HERE / "blend_onnx.py"), a.base, a.ft, str(al), str(m)], check=True)
        dj = out / f"blend_a{al}.devf.deployed.jsonl"
        if not dj.exists():  # written to .part and renamed, so a killed run is redone, never half-used
            part = dj.with_suffix(".part")
            subprocess.run([HARNESS, "--labels", f"{a.data}/devf/labels.jsonl", "--kinds", "amount,date,serial",
                            "--numb", str(m), "--reuse", a.base_devf_deployed, "--out", str(part), "--threads", str(a.threads)],
                           check=True, stdout=subprocess.DEVNULL)
            part.replace(dj)
        dc = out / f"blend_a{al}.calibB_s20k.deployed.jsonl"
        if not dc.exists():
            part = dc.with_suffix(".part")
            subprocess.run([HARNESS, "--labels", f"{a.data}/{cal}/labels.jsonl", "--kinds", "amount,date,serial",
                            "--numb", str(m), "--reuse", str(base_cal), "--out", str(part), "--threads", str(a.threads)],
                           check=True, stdout=subprocess.DEVNULL)
            part.replace(dc)
        e = evaluate(str(m), a.data, str(dj), a.cache, a.threads, str(dc))
        row = {"sha256": V.sha_file(m)}
        conds = True
        for L in ("ar", "en"):
            se, n, b, c = V.se_paired(e["items_d"], base["items_d"], e["tau_d"], base["tau_d"], L)
            cap = base["deployed"][L]["false_alarm_rate"] + V.FA_MARGIN + 2 * se
            fa, sil, bsil = e["deployed"][L]["false_alarm_rate"], e["deployed"][L]["silent"], base["deployed"][L]["silent"]
            row[L] = {"deployed_silent": sil, "base_deployed_silent": bsil, "false_alarm": fa, "cap_minus_1pp": round(cap - 0.01, 5),
                      "single_silent": e["single"][L]["silent"], "exact": e["text"][L]["exact"],
                      "pseudo_word": e["text"].get(f"{L}/kind:pseudo_word", {}).get("exact"),
                      "mixed": e["text"].get(f"{L}/kind:mixed", {}).get("exact")}
            conds &= sil <= bsil and fa <= cap - 0.01
        row["meets"] = conds
        ok[al] = conds
        res["alphas"][str(al)] = row
        print(al, json.dumps(row, ensure_ascii=False), flush=True)
    res["base_devf"] = {L: {"deployed_silent": base["deployed"][L]["silent"], "false_alarm": base["deployed"][L]["false_alarm_rate"],
                            "exact": base["text"][L]["exact"], "pseudo_word": base["text"].get(f"{L}/kind:pseudo_word", {}).get("exact")}
                        for L in ("ar", "en")}
    # both grid neighbours must meet the conditions too, so the grid ends (0.3, 0.8) are never selected
    keep = [al for i, al in enumerate(alphas) if 0 < i < len(alphas) - 1 and ok[al] and ok[alphas[i - 1]] and ok[alphas[i + 1]]]
    pick = None
    if keep:
        best = max(res["alphas"][str(al)]["ar"]["exact"] for al in keep)
        pick = min(al for al in keep if res["alphas"][str(al)]["ar"]["exact"] >= best - 0.005)
    res["eligible"], res["selected"] = keep, pick
    json.dump(res, open(out / "sweep.json", "w"), ensure_ascii=False, indent=1)
    print("eligible", keep, "selected", pick)


if __name__ == "__main__":
    main()
