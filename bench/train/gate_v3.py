"""Gate rules v3 (bench/train/PHASES.md, "## Gate (both phases), rules v3"). This file implements
that text; rec_gate.py keeps the v2 gate-A regression report.

Configurations (rule 3):
  single    the candidate alone, read here with onnxruntime (rec_gate.run_model, deletion-aware
            confidence, rule 1);
  deployed  the app's numeric reading (NumA v6-small + NumB candidate + Indic readers + agreement),
            produced by the Rust harness (tools/deployed-harness on the app branch) as one JSONL per
            set, passed with --deployed-{calib,gate}[-base].

usage:
  python bench/train/gate_v3.py gate CAND.onnx BASE.onnx DATA OUT.json \
      --deployed-calib C.jsonl --deployed-gate G.jsonl --deployed-calib-base CB.jsonl --deployed-gate-base GB.jsonl
  python bench/train/gate_v3.py single MODEL.onnx DATA SPLIT [SPLIT ...]     # writes/refreshes reads files
DATA holds calibB/, gateB_num/, gateB/ (+ gateB_vocab/), devf/ (+ devf_vocab/).
"""
import argparse, hashlib, json, math, pathlib, sys
from collections import defaultdict

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
from synth.validate import check, value  # noqa: E402
from synth.order import visual, logical  # noqa: E402
import set_manifest as SM  # noqa: E402

NUMERIC = ("amount", "date", "serial")
INDIC = set("٠١٢٣٤٥٦٧٨٩")
H1_MAX_RATE = 5e-4          # rule 4, H1: 5 per 10,000
FA_MARGIN = 0.02            # rule 6
SOFT_MIN_N = 100            # rule 5
PUNCT = [":", "،", ",", ".", "/"]
TAU_FLOOR = 0.90            # "tau is never 0": with no accepted wrong read anywhere, the app's TAU


def sha_file(p):
    return hashlib.sha256(open(p, "rb").read()).hexdigest()


def cls_of(lang, read):
    """rule 1: en-Western, ar-Western, ar-Indic (document language x digit script of the read)."""
    return f"{lang}-{'Indic' if any(c in INDIC for c in read) else 'Western'}"


def cp_upper(k, n, conf=0.95):
    """one-sided Clopper-Pearson upper bound on a rate."""
    from scipy.stats import beta
    return 1.0 if k >= n else float(beta.ppf(conf, k + 1, n - k))


# ---------------------------------------------------------------- reads (single configuration)

def reads_single(model, d, split, threads=4, cache=None):
    """id -> {"vis", "conf", "sha"}; cached as <cache>/<model sha12>.<split>.reads.jsonl (keyed by crop sha)."""
    import rec_gate as G
    msha = sha_file(model)
    cache = pathlib.Path(cache or pathlib.Path(model).parent / "reads")
    cache.mkdir(parents=True, exist_ok=True)
    f = cache / f"{msha[:12]}.{split}.reads.jsonl"
    shas = SM.crop_shas(d, split)
    if (pathlib.Path(d) / f"{split}_vocab").exists():
        shas.update(SM.crop_shas(d, f"{split}_vocab"))
    if f.exists():
        out = {}
        for line in open(f, encoding="utf-8"):
            r = json.loads(line); out[r["id"]] = r
        if len(out) == len(shas):
            return out
    G.CONF = "pmin_del"
    rows, preds, _ = G.run_model(model, d, split, threads)
    out = {}
    with open(f, "w", encoding="utf-8") as fo:
        for r, (t, p) in zip(rows, preds):
            o = {"id": r["id"], "sha": shas[r["id"]], "vis": t, "conf": round(float(p), 6)}
            out[r["id"]] = o
            fo.write(json.dumps(o, ensure_ascii=False) + "\n")
    return out


def load_rows(d, split):
    import rec_gate as G
    return G.load_rows(d, split)


# ---------------------------------------------------------------- numeric scoring

def numeric_items_single(rows, reads):
    """-> list of dicts: lang, kind, doc_type, occluded, read (logical), conf, wrong, fmt_only, parser."""
    out = []
    for r in rows:
        if r["kind"] not in NUMERIC:
            continue
        rd = reads[r["id"]]
        read = logical(rd["vis"])
        out.append(numeric_item(r, read, rd["conf"], extra_flag=False, sha=rd["sha"], vis=rd["vis"]))
    return out


def numeric_item(r, read, conf, extra_flag, sha, vis=None, voters=None):
    tv, rv = value(r["kind"], r["text"]), value(r["kind"], read)
    wrong = rv is None or rv != tv
    return {"id": r["id"], "sha": sha, "lang": r["lang"], "kind": r["kind"], "doc_type": r["doc_type"],
            "occluded": bool(r.get("occluded")), "truth": r["text"], "read": read, "vis": vis, "conf": conf,
            "wrong": wrong, "fmt_only": (not wrong) and read != r["text"], "parser": check(r["kind"], read),
            "extra_flag": extra_flag, "cls": cls_of(r["lang"], read), "voters": voters}


def numeric_items_deployed(rows, harness_jsonl):
    """Harness lines -> items. Flag = voters disagree (or none read), OR parser flag, OR min voter
    confidence < tau_class (rule 3). The value shown is the app's `shown`."""
    by = {r["id"]: r for r in rows}
    out = []
    for line in open(harness_jsonl, encoding="utf-8"):
        h = json.loads(line)
        r = by.get(h["id"])
        if r is None or r["kind"] not in NUMERIC:
            continue
        slot = {"NumA": "num_a", "NumB": "num_b", "IndicA": "indic_a", "IndicB": "indic_b"}
        used = [slot[o] for o in h.get("reads_order", []) if o in slot] or [k for k in slot.values() if h.get(k)]
        vs = [h[k] for k in used if h.get(k)]
        conf = min((v.get("p_min", 0.0) for v in vs), default=0.0)
        disagree = h.get("agreement") in ("disagree", "empty") or not vs
        out.append(numeric_item(r, h.get("shown") or "", conf, disagree, h.get("sha"),
                                voters={k: (h[k] or {}).get("raw") for k in used if h.get(k)}))
    return out


def fit_tau(items, fallback=None):
    """rule 1: per class, smallest threshold with 0 silent calibB errors; class without an accepted
    wrong read -> highest tau of the other classes (deployed: the candidate's single tau)."""
    worst = defaultdict(float); seen = set()
    for it in items:
        seen.add(it["cls"])
        if it["wrong"] and it["parser"] == "accept" and not it["extra_flag"]:
            worst[it["cls"]] = max(worst[it["cls"]], it["conf"])
    tau = {c: min(1.0, w + 1e-6) for c, w in worst.items() if w > 0}
    for c in sorted(seen | {"en-Western", "ar-Western", "ar-Indic"}):
        if c not in tau:
            if fallback and c in fallback:
                tau[c] = fallback[c]
            else:
                tau[c] = max([v for v in tau.values()] or [TAU_FLOOR])
    return tau


def flagged(it, tau):
    return it["extra_flag"] or it["parser"] == "flag" or it["conf"] < tau.get(it["cls"], max(tau.values()))


def numeric_metrics(items, tau):
    S = defaultdict(lambda: defaultdict(int))
    silent_items = []
    for it in items:
        f = flagged(it, tau)
        silent = it["wrong"] and not f
        if silent:
            silent_items.append(it)
        for k in (it["lang"], f"{it['lang']}/{it['doc_type']}", f"{it['lang']}/kind:{it['kind']}", f"{it['lang']}/cls:{it['cls']}"):
            s = S[k]; s["n"] += 1; s["wrong"] += it["wrong"]; s["silent"] += silent; s["flagged"] += f
            s["fmt_only"] += it["fmt_only"]; s["correct"] += not it["wrong"]; s["false_alarm"] += f and not it["wrong"]
            s["occ_n"] += it["occluded"]; s["occ_wrong_unflagged"] += it["occluded"] and it["wrong"] and not f
    out = {}
    for k, s in S.items():
        o = dict(s)
        o["false_alarm_rate"] = round(s["false_alarm"] / max(1, s["correct"]), 5)
        o["flag_rate"] = round(s["flagged"] / max(1, s["n"]), 5)
        if k.count("/") == 0:
            o["silent_cp_upper"] = round(cp_upper(s["silent"], s["n"]), 7)
        out[k] = o
    return out, silent_items


def se_paired(cand, base, tau_c, tau_b, lang):
    """rule 6: SE_paired = sqrt(b + c) / n over reads correct under both models; b, c = flagged by one only."""
    bi = {it["id"]: it for it in base if it["lang"] == lang}
    n = b = c = 0
    for it in cand:
        o = bi.get(it["id"])
        if it["lang"] != lang or o is None or it["wrong"] or o["wrong"]:
            continue
        n += 1
        fc, fb = flagged(it, tau_c), flagged(o, tau_b)
        b += fc and not fb; c += fb and not fc
    return math.sqrt(b + c) / max(1, n), n, b, c


# ---------------------------------------------------------------- text scoring (rule 5, reported extras)

def lev(a, b):
    import rec_gate as G
    return G.lev(a, b)


def reads_deployed_text(harness_jsonl):
    """harness --text output -> id -> {"vis", "conf"} (the app keeps logical order; compared in visual order)."""
    out = {}
    for line in open(harness_jsonl, encoding="utf-8"):
        h = json.loads(line)
        out[h["id"]] = {"id": h["id"], "sha": h.get("sha"), "vis": visual(h.get("raw") or ""), "conf": h.get("p_min", 0.0)}
    return out


def text_metrics(rows, reads):
    S = defaultdict(lambda: defaultdict(float))
    punct = defaultdict(lambda: [0, 0]); edge = defaultdict(lambda: [0, 0, 0]); sev = defaultdict(lambda: [0, 0])
    for r in rows:
        t = reads[r["id"]]["vis"]; truth = visual(r["text"]); L = r["lang"]
        ok = t == truth
        for key in (L, f"{L}/{r['doc_type']}", f"{L}/kind:{r['kind']}", f"{L}/font:{r['font']}"):
            s = S[key]; s["n"] += 1; s["exact"] += ok
            s["ed"] += lev(t, truth); s["chars"] += len(truth)
            tw, pw = truth.split(), t.split()
            s["wed"] += lev(tw, pw); s["words"] += len(tw)
            if r.get("indic"):
                s["indic_n"] += 1; s["indic_exact"] += ok
        for ch in PUNCT:
            k = truth.count(ch)
            if k:
                punct[f"{L}:{ch}"][0] += k; punct[f"{L}:{ch}"][1] += min(k, t.count(ch))
        if truth:
            e = edge[L]; e[0] += 1; e[1] += t[:1] == truth[:1]; e[2] += t[-1:] == truth[-1:]
        if not ok:
            strip = lambda s: "".join(c for c in s if c.isalnum())
            sev[L][1 if strip(t) == strip(truth) else 0] += 1
    out = {}
    for k, s in S.items():
        o = {"n": int(s["n"]), "exact": round(s["exact"] / s["n"], 4), "cer": round(s["ed"] / max(1, s["chars"]), 4),
             "word_acc": round(1 - s["wed"] / max(1, s["words"]), 4)}
        if s["indic_n"]:
            o.update(indic_n=int(s["indic_n"]), indic_exact=round(s["indic_exact"] / s["indic_n"], 4))
        out[k] = o
    rep = {"punct_recall": {k: round(v[1] / v[0], 4) for k, v in punct.items()},
           "edge": {L: {"first": round(e[1] / e[0], 4), "last": round(e[2] / e[0], 4)} for L, e in edge.items()},
           "errors_by_severity": {L: {"S1_letter_or_word": v[0], "S2_space_or_punct_only": v[1]} for L, v in sev.items()}}
    return out, rep


def tol(p, n):
    return max(0.01, 2 * math.sqrt(p * (1 - p) / max(1, n)))


def soft_regressions(new, base):
    """rule 5 (incl. the memorisation guard: pseudo_word, unseen_word, vocab_heldout are ordinary slices
    with no further exemption). Judged: ar/en overall and lang/doc_type, lang/kind slices with n >= 100."""
    regs, notes = [], []
    for k, b in base.items():
        if "/font:" in k or k not in new or (k.count("/") == 1 and b["n"] < SOFT_MIN_N) or k.count("/") > 1:
            continue
        n = new[k]
        for m, hi in (("exact", True), ("word_acc", True), ("indic_exact", True), ("cer", False)):
            if m not in b:
                continue
            nn = b.get("indic_n", b["n"]) if m == "indic_exact" else b["n"]
            d = (b[m] - n.get(m, 0)) if hi else (n.get(m, 0) - b[m])
            if d > tol(b[m], nn):
                regs.append((k, m, b[m], n.get(m)))
            elif d > 0:
                notes.append((k, m, b[m], n.get(m)))
    return regs, notes


# ---------------------------------------------------------------- the gate

def item_dump(items):
    return [{k: it[k] for k in ("id", "sha", "lang", "kind", "truth", "read", "conf", "cls", "voters") if k in it} for it in items]


def gate(a):
    d = a.data
    base_sha, cand_sha = sha_file(a.base), sha_file(a.cand)
    sets = {s: SM.manifest_sha(d, s) for s in ("calibB", "gateB_num", "gateB", "gateB_vocab")}
    calib_rows, gnum_rows = load_rows(d, "calibB"), load_rows(d, "gateB_num")
    text_rows = load_rows(d, "gateB")  # + gateB_vocab
    res = {"rules": "v3", "candidate": {"file": pathlib.Path(a.cand).name, "sha256": cand_sha},
           "baseline": {"file": pathlib.Path(a.base).name, "sha256": base_sha}, "sets": sets}
    R = {}
    for who, model in (("cand", a.cand), ("base", a.base)):
        rc = reads_single(model, d, "calibB", a.threads, a.cache)
        rg = reads_single(model, d, "gateB_num", a.threads, a.cache)
        rt = reads_single(model, d, "gateB", a.threads, a.cache)
        cal_s = numeric_items_single(calib_rows, rc)
        tau_s = fit_tau(cal_s)
        gate_s = numeric_items_single(gnum_rows, rg)
        dc = getattr(a, f"deployed_calib{'_base' if who == 'base' else ''}")
        dg = getattr(a, f"deployed_gate{'_base' if who == 'base' else ''}")
        cal_d = numeric_items_deployed(calib_rows, dc)
        tau_d = fit_tau(cal_d, fallback=tau_s)
        gate_d = numeric_items_deployed(gnum_rows, dg)
        dt = getattr(a, f"deployed_text{'_base' if who == 'base' else ''}")
        R[who] = dict(tau_s=tau_s, tau_d=tau_d, gate_s=gate_s, gate_d=gate_d, text=rt,
                      text_d=reads_deployed_text(dt) if dt else None)
    out = {}
    for who in ("cand", "base"):
        x = R[who]
        ms, sil_s = numeric_metrics(x["gate_s"], x["tau_s"])
        md, sil_d = numeric_metrics(x["gate_d"], x["tau_d"])
        tm, trep = text_metrics(text_rows, x["text"])
        tdm, tdrep = text_metrics(text_rows, x["text_d"]) if x["text_d"] else (None, None)
        occ_text = [r["id"] for r in text_rows if r.get("occluded") and x["text"][r["id"]]["vis"] != visual(r["text"])
                    and x["text"][r["id"]]["conf"] >= min(x["tau_s"].values())]
        out[who] = {"tau_single": x["tau_s"], "tau_deployed": x["tau_d"], "numeric_single": ms, "numeric_deployed": md,
                    "text_single": tm, "text_report": trep, "text_deployed": tdm, "text_report_deployed": tdrep, "occluded_text_wrong_unflagged_single": len(occ_text),
                    "silent_items_single": item_dump(sil_s), "silent_items_deployed": item_dump(sil_d),
                    "occluded_wrong_unflagged_deployed": item_dump([it for it in x["gate_d"] if it["occluded"] and it["wrong"] and not flagged(it, x["tau_d"])])}
    res["results"] = out
    C, B = out["cand"], out["base"]
    hard, soft = [], []
    for L in ("ar", "en"):
        cd, bd = C["numeric_deployed"].get(L, {}), B["numeric_deployed"].get(L, {})
        cs, bs = C["numeric_single"].get(L, {}), B["numeric_single"].get(L, {})
        if cd.get("silent_cp_upper", 1) > H1_MAX_RATE:
            hard.append(("H1", L, cd.get("silent"), cd.get("n"), cd.get("silent_cp_upper")))
        if cd.get("silent", 0) > bd.get("silent", 0) + 1 or cs.get("silent", 0) > bs.get("silent", 0):
            hard.append(("H1n", L, {"deployed": [bd.get("silent"), cd.get("silent")], "single": [bs.get("silent"), cs.get("silent")]}))
        if cd.get("occ_wrong_unflagged", 0) > bd.get("occ_wrong_unflagged", 0):
            hard.append(("H2", L, bd.get("occ_wrong_unflagged"), cd.get("occ_wrong_unflagged")))
        se, n, b, c = se_paired(R["cand"]["gate_d"], R["base"]["gate_d"], R["cand"]["tau_d"], R["base"]["tau_d"], L)
        cap = bd.get("false_alarm_rate", 0) + FA_MARGIN + 2 * se
        res.setdefault("review_cost", {})[L] = {"base": bd.get("false_alarm_rate"), "cand": cd.get("false_alarm_rate"),
                                                "se_paired": round(se, 5), "n_both_correct": n, "b": b, "c": c, "cap": round(cap, 5)}
        if cd.get("false_alarm_rate", 0) > cap:
            soft.append(("review_cost", L, bd.get("false_alarm_rate"), cd.get("false_alarm_rate"), round(cap, 5)))
    # H3: flag-only kinds (handwriting) are 100% flagged
    for L in ("ar", "en"):
        hw = C["numeric_deployed"].get(f"{L}/kind:handwriting")
        if hw and hw["flagged"] < hw["n"]:
            hard.append(("H3", L, hw["flagged"], hw["n"]))
    tk = "text_deployed" if C["text_deployed"] and B["text_deployed"] else "text_single"
    regs, notes = soft_regressions(C[tk], B[tk])
    soft += [("text",) + tuple(r) for r in regs]
    res["text_config"] = tk
    res["hard_failures"], res["soft_failures"], res["drops_within_tolerance"] = hard, soft, notes
    # rule 7
    if not hard and not soft:
        v = "ACCEPT"
    else:
        only_h1 = all(h[0] == "H1" for h in hard) and not soft
        fewer = all(C["numeric_deployed"][L]["silent"] < B["numeric_deployed"][L]["silent"]
                    for L in ("ar", "en") if C["numeric_deployed"].get(L, {}).get("silent") or B["numeric_deployed"].get(L, {}).get("silent"))
        no_new = all(not (s.get("silent") and not B["numeric_deployed"].get(k, {}).get("silent"))
                     for k, s in C["numeric_deployed"].items() if k.count("/") == 1)
        v = "PROVISIONAL" if only_h1 and fewer and no_new else "REJECT"
    res["verdict"] = v
    json.dump(res, open(a.out, "w"), ensure_ascii=False, indent=1)
    for L in ("ar", "en"):
        print(L, "deployed", {k: C["numeric_deployed"].get(L, {}).get(k) for k in ("n", "silent", "silent_cp_upper", "false_alarm_rate")},
              "single", {k: C["numeric_single"].get(L, {}).get(k) for k in ("silent", "false_alarm_rate")},
              "text", C["text_single"].get(L))
    print("verdict", v, "hard", hard, "soft", soft)


def add_voters(items, extra):
    """Extra single-model voters on top of a deployed group: a voter whose VALUE differs from the shown
    value flags the cell (any disagreement flags); confidence = min over all voters (rule 3)."""
    out = []
    for it in items:
        it = dict(it)
        for name, reads in extra.items():
            rd = reads[it["id"]]
            v = logical(rd["vis"])
            if value(it["kind"], v) != value(it["kind"], it["read"]):
                it["extra_flag"] = True
            it["conf"] = min(it["conf"], rd["conf"])
            it["voters"] = dict(it["voters"] or {}, **{name: v})
        out.append(it)
    return out


def vote(a):
    """Voting groups on gateB numeric (rules v3: calibB taus per class, H1 Clopper-Pearson)."""
    d = a.data
    calib_rows, gnum_rows = load_rows(d, "calibB"), load_rows(d, "gateB_num")
    res = {"rules": "v3", "sets": {s: SM.manifest_sha(d, s) for s in ("calibB", "gateB_num")}, "groups": {}}
    for spec in a.group:
        # NAME=deployed_calib.jsonl,deployed_gate.jsonl[+voter.onnx...]
        name, rest = spec.split("=", 1)
        files, *voters = rest.split("+")
        dc, dg = files.split(",")
        extra_c = {pathlib.Path(v).stem: reads_single(v, d, "calibB", a.threads, a.cache) for v in voters}
        extra_g = {pathlib.Path(v).stem: reads_single(v, d, "gateB_num", a.threads, a.cache) for v in voters}
        cal = add_voters(numeric_items_deployed(calib_rows, dc), extra_c)
        gat = add_voters(numeric_items_deployed(gnum_rows, dg), extra_g)
        tau = fit_tau(cal, fallback=fit_tau(cal))
        m, sil = numeric_metrics(gat, tau)
        row = {"tau": tau, "voters": voters, "files": [dc, dg]}
        for L in ("ar", "en"):
            x = m.get(L, {})
            acc = round(x.get("correct", 0) / max(1, x.get("n", 1)), 5)
            row[L] = {"n": x.get("n"), "accuracy": acc, "flag_rate": x.get("flag_rate"), "false_alarm_rate": x.get("false_alarm_rate"),
                      "silent": x.get("silent"), "silent_cp_upper": x.get("silent_cp_upper"),
                      "pass": x.get("silent", 1) == 0 and x.get("silent_cp_upper", 1) <= H1_MAX_RATE}
        row["accept"] = row["ar"]["pass"] and row["en"]["pass"]
        row["silent_items"] = item_dump(sil)
        res["groups"][name] = row
        print(name, {L: {k: row[L][k] for k in ("accuracy", "flag_rate", "silent", "silent_cp_upper")} for L in ("ar", "en")}, "accept", row["accept"], flush=True)
    json.dump(res, open(a.out, "w"), ensure_ascii=False, indent=1)


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    g = sub.add_parser("gate")
    g.add_argument("cand"); g.add_argument("base"); g.add_argument("data"); g.add_argument("out")
    for k in ("deployed-calib", "deployed-gate", "deployed-calib-base", "deployed-gate-base"):
        g.add_argument(f"--{k}", required=True)
    g.add_argument("--deployed-text"); g.add_argument("--deployed-text-base")
    g.add_argument("--threads", type=int, default=4); g.add_argument("--cache")
    v = sub.add_parser("vote")
    v.add_argument("data"); v.add_argument("out")
    v.add_argument("--group", action="append", required=True,
                   help="NAME=DEPLOYED_CALIB.jsonl,DEPLOYED_GATE.jsonl[+EXTRA_VOTER.onnx ...]")
    v.add_argument("--threads", type=int, default=4); v.add_argument("--cache")
    s = sub.add_parser("single")
    s.add_argument("model"); s.add_argument("data"); s.add_argument("splits", nargs="+")
    s.add_argument("--threads", type=int, default=4); s.add_argument("--cache")
    a = ap.parse_args()
    if a.cmd == "gate":
        gate(a)
    elif a.cmd == "vote":
        vote(a)
    else:
        for sp in a.splits:
            n = len(reads_single(a.model, a.data, sp, a.threads, a.cache))
            print(sp, n, "reads")


if __name__ == "__main__":
    main()
