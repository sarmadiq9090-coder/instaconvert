"""Held-out gate for line recognisers (ONNX, PP-OCR rec I/O: N,3,48,W BGR in [-1,1] -> N,T,C probs).

Protocol (same for every model, so baseline and candidate are compared fairly):
 1. Run the model on CALIB (calib fonts, calib seeds). Choose tau = the smallest confidence
    threshold with 0 silent errors on calib numeric cells (amount, date, serial):
    silent = wrong AND strict parser accepts AND p_min >= tau.
 2. Run on GATE (gate fonts never used in training or calibration, gate seeds) with that tau.
 3. Report Arabic and English side by side, per doc_type and per kind: exact, CER, word accuracy,
    Arabic-Indic digit exact, numeric silent errors and flag rate, occluded (stamp/signature) slice.
 4. --baseline B.json: REJECT if the candidate is worse than the baseline on ANY metric for EITHER
    language (overall, per doc_type, per kind), or has any silent error on the gate.

usage: python bench/train/rec_gate.py MODEL.onnx DATA_DIR OUT.json [--baseline BASE.json] [--threads 3]
"""
import argparse, json, pathlib, sys, time
from collections import defaultdict
import numpy as np
from PIL import Image

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
from synth.validate import check  # noqa: E402
from synth.order import visual, logical  # noqa: E402

NUMERIC = ("amount", "date", "serial")


def load_rows(d, split):
    rows = [dict(json.loads(x), _split=split) for x in open(pathlib.Path(d) / split / "labels.jsonl", encoding="utf-8")]
    if not split.endswith("_vocab") and (pathlib.Path(d) / f"{split}_vocab" / "labels.jsonl").exists():
        rows += load_rows(d, f"{split}_vocab")  # held-out vocabulary slice (doc_type vocab_heldout)
    return rows


def batches(rows, d, split, bs=32):
    order = sorted(range(len(rows)), key=lambda i: Image.open(f"{d}/{rows[i]['_split']}/img/{rows[i]['id']}.png").size[0])
    for k in range(0, len(order), bs):
        idx = order[k:k + bs]
        ims = [np.asarray(Image.open(f"{d}/{rows[i]['_split']}/img/{rows[i]['id']}.png").convert("RGB"))[:, :, ::-1] for i in idx]
        W = max(320, max(im.shape[1] for im in ims))
        x = np.zeros((len(ims), 3, 48, W), np.float32)
        for j, im in enumerate(ims):
            x[j, :, :, : im.shape[1]] = (im.astype(np.float32).transpose(2, 0, 1) / 255.0 - 0.5) / 0.5
        yield idx, x


CONF = "pmin_del"  # set by --conf


def ctc_decode(probs, chars):
    """greedy CTC -> (text, confidence).
    pmin: min probability over emitted chars. It cannot see a confident DELETION (a dropped comma or
    zero emits nothing), so pmin_del (council decision 2026-11-06) also takes the strongest non-blank
    probability on frames decoded as blank: conf = min(p_min, 1 - max_blank_frames(max non-blank p))."""
    am = probs.argmax(-1); pm = probs.max(-1)
    out, ps, prev = [], [], -1
    for t, i in enumerate(am):
        i = int(i)
        if i != prev and i != 0:
            out.append(chars[i]); ps.append(float(pm[t]))
        elif i == prev and i != 0 and ps:
            ps[-1] = max(ps[-1], float(pm[t]))
        prev = i
    p = min(ps) if ps else 0.0
    if CONF == "pmin_del":
        blank = am == 0
        if blank.any():
            p = min(p, 1.0 - float(probs[blank, 1:].max()))
    return "".join(out), p


def normalise(s):
    from make_rec_data import normalise as n
    return n(s)


def run_model(model, d, split, threads):
    import onnxruntime as ort
    so = ort.SessionOptions(); so.intra_op_num_threads = threads
    sess = ort.InferenceSession(model, so, providers=["CPUExecutionProvider"])
    meta = sess.get_modelmeta().custom_metadata_map
    chars = ["<blank>"] + meta["character"].splitlines() + [" "]
    rows = load_rows(d, split)
    preds = [None] * len(rows); t0 = time.time()
    name = sess.get_inputs()[0].name
    for idx, x in batches(rows, d, split):
        pr = sess.run(None, {name: x})[0]
        for j, i in enumerate(idx):
            txt, p = ctc_decode(pr[j], chars)
            preds[i] = (normalise(txt), p)  # visual order, as emitted
    return rows, preds, (time.time() - t0) / max(1, len(rows))


def lev(a, b):
    if a == b:
        return 0
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (ca != cb)))
        prev = cur
    return prev[-1]


def fit_tau(rows, preds):
    worst = 0.0
    for r, (txt, p) in zip(rows, preds):
        if r["kind"] in NUMERIC and txt != visual(r["text"]) and check(r["kind"], logical(txt)) == "accept":
            worst = max(worst, p)
    return min(1.0, worst + 1e-6) if worst > 0 else 0.0


def score(rows, preds, tau):
    S = defaultdict(lambda: defaultdict(float))

    def add(key, r, txt, p):
        s = S[key]; s["n"] += 1
        truth = visual(r["text"])
        ok = txt == truth; s["exact"] += ok
        s["ed"] += lev(txt, truth); s["chars"] += len(truth)
        tw, pw = truth.split(), txt.split()
        s["wed"] += lev(tw, pw); s["words"] += len(tw)
        if r["kind"] in NUMERIC:
            s["num_n"] += 1
            flagged = check(r["kind"], logical(txt)) == "flag" or p < tau
            s["num_flagged"] += flagged
            s["num_silent"] += (not ok) and not flagged
            s["num_wrong"] += not ok
        if r.get("indic"):
            s["indic_n"] += 1; s["indic_exact"] += ok
        if r.get("occluded"):
            s["occ_n"] += 1; s["occ_wrong_unflagged"] += (not ok) and p >= tau and (r["kind"] not in NUMERIC or check(r["kind"], logical(txt)) == "accept")

    for r, (txt, p) in zip(rows, preds):
        L = r["lang"]
        for key in (L, f"{L}/{r['doc_type']}", f"{L}/kind:{r['kind']}", f"{L}/{r['doc_type']}/kind:{r['kind']}",
                    f"{L}/style:{r['style']}", "all"):
            add(key, r, txt, p)
        for field in ("profile", "deco"):  # gate2 only: phone photos, and form fields per style
            if field in r:
                add(f"{L}/{field}:{r[field]}", r, txt, p)
    out = {}
    for k, s in sorted(S.items()):
        o = {"n": int(s["n"]), "exact": round(s["exact"] / s["n"], 4), "cer": round(s["ed"] / max(1, s["chars"]), 4),
             "word_acc": round(1 - s["wed"] / max(1, s["words"]), 4)}
        if s["num_n"]:
            o.update(num_n=int(s["num_n"]), num_silent=int(s["num_silent"]), num_wrong=int(s["num_wrong"]),
                     num_flag_rate=round(s["num_flagged"] / s["num_n"], 4))
        if s["indic_n"]:
            o.update(indic_n=int(s["indic_n"]), indic_exact=round(s["indic_exact"] / s["indic_n"], 4))
        if s["occ_n"]:
            o.update(occ_n=int(s["occ_n"]), occ_wrong_unflagged=int(s["occ_wrong_unflagged"]))
        out[k] = o
    return out


HIGHER = ("exact", "word_acc", "indic_exact")   # soft rate metrics (tolerance below)
LOWER = ("cer",)
MIN_N = 100  # smaller slices are judged only inside their language total


def tol(p, n):
    """allowed drop for a rate metric: max(1 point, 2 standard errors of the baseline value)."""
    return max(0.01, 2 * (p * (1 - p) / max(1, n)) ** 0.5)


def judged(k):
    return k != "all" and k.count("/") <= 1 and "/style:" not in k


def compare(new, base):
    """Council rules 2026-11-06 (PHASES.md, Gate step 4). -> (hard failures, soft regressions, notes)."""
    hard, soft, notes = [], [], []
    for L in ("ar", "en"):
        if L not in base or L not in new:
            continue
        b, n = base[L], new[L]
        if n.get("num_silent", 0):
            hard.append((L, "num_silent", b.get("num_silent", 0), n["num_silent"]))           # H1
        if n.get("occ_wrong_unflagged", 0) > b.get("occ_wrong_unflagged", 0):
            hard.append((L, "occ_wrong_unflagged", b.get("occ_wrong_unflagged", 0), n["occ_wrong_unflagged"]))  # H2
        if "num_flag_rate" in b and n.get("num_flag_rate", 0) > b["num_flag_rate"] + tol(b["num_flag_rate"], b["num_n"]):
            soft.append((L, "num_flag_rate", b["num_flag_rate"], n["num_flag_rate"]))         # review cost
    for k, b in base.items():
        if not judged(k) or k not in new:
            continue
        n = new[k]
        if b["n"] < MIN_N and k.count("/") == 1:
            continue
        for m in HIGHER:
            if m in b and n.get(m, 0) < b[m] - tol(b[m], b.get("indic_n" if m == "indic_exact" else "n", b["n"])):
                soft.append((k, m, b[m], n.get(m)))
            elif m in b and n.get(m, 0) < b[m]:
                notes.append((k, m, b[m], n.get(m)))
        for m in LOWER:
            if m in b and n.get(m, 0) > b[m] + tol(b[m], b["n"]):
                soft.append((k, m, b[m], n.get(m)))
            elif m in b and n.get(m, 0) > b[m]:
                notes.append((k, m, b[m], n.get(m)))
    return hard, soft, notes


def verdict(new, base):
    hard, soft, notes = compare(new, base)
    if not hard and not soft:
        return "ACCEPT", hard, soft, notes
    # PROVISIONAL: only H1 fails, and the candidate is strictly safer than the baseline
    only_h1 = all(m == "num_silent" for _, m, _, _ in hard) and not soft
    safer = all(new[L].get("num_silent", 0) < base[L].get("num_silent", 0) for L in ("ar", "en") if new[L].get("num_silent", 0))
    no_new = all(not (new[k].get("num_silent", 0) and not b.get("num_silent", 0))
                 for k, b in base.items() if judged(k) and k in new and "num_silent" in b)
    return ("PROVISIONAL" if only_h1 and safer and no_new else "REJECT"), hard, soft, notes


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("model"); ap.add_argument("data"); ap.add_argument("out")
    ap.add_argument("--baseline", action="append", default=[], help="repeat to report against several baselines")
    ap.add_argument("--threads", type=int, default=3)
    ap.add_argument("--dump", help="write every gate read to this JSONL (outside git), for the next round's analysis")
    ap.add_argument("--split", default="gate", choices=("gate", "dev", "devf"), help="dev, devf: recipe tuning (fresh seeds, other fonts)")
    ap.add_argument("--conf", choices=("pmin", "pmin_del"), default="pmin_del",
                    help="confidence rule; baseline and candidate must use the same one")
    a = ap.parse_args()
    global CONF
    CONF = a.conf
    import hashlib
    sha = hashlib.sha256(open(a.model, "rb").read()).hexdigest()
    crow, cpred, _ = run_model(a.model, a.data, "calib", a.threads)
    tau = fit_tau(crow, cpred)
    calib = score(crow, cpred, tau)
    grow, gpred, ms = run_model(a.model, a.data, a.split, a.threads)
    gate = score(grow, gpred, tau)
    res = {"model": pathlib.Path(a.model).name, "sha256": sha, "split": a.split, "tau": tau, "conf": a.conf, "order": "visual",
           "s_per_crop_batched": round(ms, 4), "calib": {k: v for k, v in calib.items() if k.count("/") == 0},
           "gate": gate,
           "errors_sample": [{"id": r["id"], "kind": r["kind"], "truth": visual(r["text"]), "read": t, "p_min": round(p, 3)}
                             for r, (t, p) in zip(grow, gpred) if t != visual(r["text"])][:80]}
    # gate2: new kinds and phone photos, not a rules v3 set. The gate above keeps its calib-only tau, so it
    # stays comparable with older JSONs. gate2 uses tau2, fitted on calib + calib2: a threshold that
    # has never seen a phone photo cannot be expected to hold on one.
    gate2, g2row, g2pred = None, [], []
    if a.split == "gate" and (pathlib.Path(a.data) / "gate2" / "labels.jsonl").exists():
        c2row, c2pred, _ = run_model(a.model, a.data, "calib2", a.threads)
        tau2 = fit_tau(crow + c2row, cpred + c2pred)
        g2row, g2pred, _ = run_model(a.model, a.data, "gate2", a.threads)
        gate2 = score(g2row, g2pred, tau2)
        res.update(tau2=tau2, gate2=gate2, calib2={k: v for k, v in score(c2row, c2pred, tau2).items() if k.count("/") == 0})
        res["errors_sample2"] = [{"id": r["id"], "kind": r["kind"], "truth": visual(r["text"]), "read": t, "p_min": round(p, 3)}
                                 for r, (t, p) in zip(g2row, g2pred) if t != visual(r["text"])][:80]
    res["vs"] = {}
    for path in a.baseline:
        base = json.load(open(path, encoding="utf-8"))
        if base.get("conf", "pmin") != a.conf:
            raise SystemExit(f"baseline used conf={base.get('conf', 'pmin')}, candidate {a.conf}: re-run the baseline")
        v, hard, soft, notes = verdict(gate, base["gate"])
        row = {"sha256": base.get("sha256"), "verdict": v, "hard_failures": hard, "regressions": soft, "drops_within_tolerance": notes}
        if gate2 and base.get("gate2"):
            v2, hard2, soft2, notes2 = verdict(gate2, base["gate2"])
            row["gate2"] = {"verdict": v2, "hard_failures": hard2, "regressions": soft2, "drops_within_tolerance": notes2}
        res["vs"][pathlib.Path(path).name] = row
    if a.baseline:  # the first baseline's numbers at the top level, as before
        first = next(iter(res["vs"].values()))
        res.update(verdict=first["verdict"], hard_failures=first["hard_failures"], regressions=first["regressions"],
                   drops_within_tolerance=first["drops_within_tolerance"])
    json.dump(res, open(a.out, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    if a.dump:
        with open(a.dump, "w", encoding="utf-8") as fo:
            for r, (t, p) in list(zip(grow, gpred)) + list(zip(g2row, g2pred)):
                fo.write(json.dumps({"id": r["id"], "split": r["_split"], "lang": r["lang"], "doc_type": r["doc_type"], "kind": r["kind"],
                                     "truth": visual(r["text"]), "read": t, "p_min": round(p, 4), "occluded": r.get("occluded"),
                                     "profile": r.get("profile"), "font": r["font"]}, ensure_ascii=False) + "\n")
    for k in ("ar", "en"):
        print(k, json.dumps(gate.get(k), ensure_ascii=False))
    if gate2:
        for k in ("ar", "en", "ar/profile:phone", "en/profile:phone"):
            print("gate2", k, json.dumps(gate2.get(k), ensure_ascii=False))
    print("tau", tau, "tau2", res.get("tau2"), "verdict", res.get("verdict"), "hard", res.get("hard_failures"), "soft", res.get("regressions"))


if __name__ == "__main__":
    main()
