"""Deployed text accuracy per group on gateB text + gateB_vocab (rules v3 rule 5 slices) for several models.
Silent text error = line read wrong with p_min >= 0.90 (the app's TAU in checks/agreement), i.e. not flagged."""
import json, sys
sys.path.insert(0, "/home/user/instaconvert/bench/train")
import gate_v3 as V
from synth.order import visual
D = "/home/user/ic-models/data/v3"; R = "/home/user/ic-models/deployed/runs"
rows = V.load_rows(D, "gateB")
out = {}
for n in sys.argv[1:]:
    reads = {}
    for s in ("gateB", "gateB_vocab"):
        reads.update(V.reads_deployed_text(f"{R}/{n}_{s}.text.jsonl"))
    tm, rep = V.text_metrics(rows, reads)
    sil = {}
    for r in rows:
        rd = reads[r["id"]]
        if rd["vis"] != visual(r["text"]) and rd["conf"] >= 0.90:
            for k in (r["lang"], f"{r['lang']}/kind:{r['kind']}", f"{r['lang']}/{r['doc_type']}"):
                sil[k] = sil.get(k, 0) + 1
    out[n] = {"metrics": tm, "silent_p090": sil, "report": rep}
json.dump(out, open("/home/user/instaconvert/bench/train/results/text_deployed_gateB.json", "w"), ensure_ascii=False, indent=1)
keys = ["ar", "en", "ar/kind:mixed", "en/kind:mixed", "ar/kind:text", "ar/kind:field", "ar/letter", "ar/memo", "ar/invoice", "ar/statement",
        "en/letter", "en/invoice", "ar/kind:pseudo_word", "ar/vocab_heldout"]
for k in keys:
    print(k.ljust(22), " | ".join(f"{n}: {out[n]['metrics'].get(k,{}).get('exact','-')} s{out[n]['silent_p090'].get(k,0)}" for n in out))
