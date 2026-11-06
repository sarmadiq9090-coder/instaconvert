"""Single-configuration report on devf (rules v3, rule 8), for a local round: no sealed set is touched,
and this gives no verdict. tau_class(single) is fitted on calibB_s20k, the first 20,000 calibB
crops, as sweep_v3.py declares; the deployed configuration and gateB stay with the council.

Early stop (rule 8), judged in this configuration: devf pseudo_word exact below the base minus the
tolerance, or more single silent errors than the base, in either language.

usage: python bench/train/devf_report.py MODEL.onnx BASE.onnx DATA OUT.json [--threads 4] [--cache DIR]
exit code 3 when the early-stop rule fires, so a script can pause the run.
"""
import argparse, json, os, pathlib, sys

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
import gate_v3 as V  # noqa: E402


def calib_subset(d, n=20000):
    """calibB_s20k: the first n calibB crops, hard links (symlinks need privileges on Windows)."""
    src, dst = pathlib.Path(d) / "calibB", pathlib.Path(d) / "calibB_s20k"
    if not (dst / "labels.jsonl").exists():
        (dst / "img").mkdir(parents=True, exist_ok=True)
        lines = open(src / "labels.jsonl", encoding="utf-8").readlines()[:n]
        for line in lines:
            rid = json.loads(line)["id"]
            if not (dst / "img" / f"{rid}.png").exists():
                os.link(src / "img" / f"{rid}.png", dst / "img" / f"{rid}.png")
        open(dst / "labels.jsonl", "w", encoding="utf-8").writelines(lines)
    return "calibB_s20k"


def measure(model, d, threads, cache):
    cal = calib_subset(d)
    rows_c, rows_d = V.load_rows(d, cal), V.load_rows(d, "devf")
    tau = V.fit_tau(V.numeric_items_single(rows_c, V.reads_single(model, d, cal, threads, cache)))
    rd = V.reads_single(model, d, "devf", threads, cache)
    num, silent = V.numeric_metrics(V.numeric_items_single(rows_d, rd), tau)
    text, rep = V.text_metrics(rows_d, rd)
    return dict(sha256=V.sha_file(model), tau_single=tau, numeric_single=num, text_single=text, text_report=rep, silent_items=V.item_dump(silent))


def row(m, L):
    n, t = m["numeric_single"].get(L, {}), m["text_single"]
    g = lambda k: t.get(f"{L}/{k}", {}).get("exact")
    return {"exact": t[L]["exact"], "cer": t[L]["cer"], "word_acc": t[L]["word_acc"], "indic_exact": t[L].get("indic_exact"),
            "pseudo_word": g("kind:pseudo_word"), "unseen_word": g("kind:unseen_word"), "vocab_heldout": g("vocab_heldout"), "mixed": g("kind:mixed"),
            "num_n": n.get("n"), "silent": n.get("silent"), "wrong": n.get("wrong"), "false_alarm": n.get("false_alarm_rate"), "flag_rate": n.get("flag_rate"),
            "occ_wrong_unflagged": n.get("occ_wrong_unflagged")}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("model"); ap.add_argument("base"); ap.add_argument("data"); ap.add_argument("out")
    ap.add_argument("--threads", type=int, default=4); ap.add_argument("--cache")
    a = ap.parse_args()
    c, b = measure(a.model, a.data, a.threads, a.cache), measure(a.base, a.data, a.threads, a.cache)
    stop = []
    for L in ("ar", "en"):
        kb, kc = b["text_single"][f"{L}/kind:pseudo_word"], c["text_single"][f"{L}/kind:pseudo_word"]
        if kc["exact"] < kb["exact"] - V.tol(kb["exact"], kb["n"]):
            stop.append((L, "pseudo_word", kb["exact"], kc["exact"]))
        if c["numeric_single"][L]["silent"] > b["numeric_single"][L]["silent"]:
            stop.append((L, "single_silent", b["numeric_single"][L]["silent"], c["numeric_single"][L]["silent"]))
    regs, notes = V.soft_regressions(c["text_single"], b["text_single"])
    res = {"rules": "v3", "report": "devf, single configuration; no verdict", "set": V.SM.manifest_sha(a.data, "devf"),
           "candidate": c, "base": b, "summary": {L: {"cand": row(c, L), "base": row(b, L)} for L in ("ar", "en")},
           "early_stop": stop, "text_regressions": regs, "text_drops_within_tolerance": notes}
    json.dump(res, open(a.out, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    for L in ("ar", "en"):
        print(L, "base", json.dumps(row(b, L), ensure_ascii=False))
        print(L, "cand", json.dumps(row(c, L), ensure_ascii=False))
    print("devf manifest", res["set"][:16], "early stop:", stop or "no", "text regressions:", len(regs))
    sys.exit(3 if stop else 0)


if __name__ == "__main__":
    main()
