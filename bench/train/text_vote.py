"""Text voting: flag a line when the second reader (single reads) disagrees with the main reader (deployed
text reads), or the main reader's p_min < tau. Reports per language and per kind: accuracy of the main
reader, silent (wrong and not flagged) and flag rate. usage: text_vote.py SPLIT MAIN VOTER.onnx [TAU ...]"""
import sys
sys.path.insert(0, "/home/user/instaconvert/bench/train")
import gate_v3 as V
from synth.order import visual
D = "/home/user/ic-models/data/v3"; R = "/home/user/ic-models/deployed/runs"
split, main, voter = sys.argv[1:4]; taus = [float(t) for t in sys.argv[4:]] or [0.0, 0.9]
rows = V.load_rows(D, split)
t = {}
for s in (split, f"{split}_vocab"):
    t.update(V.reads_deployed_text(f"{R}/{main}_{s}.text.jsonl"))
v = V.reads_single(voter, D, split, cache="/home/user/ic-models/reads")
for L in ("ar", "en"):
    rs = [r for r in rows if r["lang"] == L]; N = len(rs)
    acc = sum(t[r["id"]]["vis"] == visual(r["text"]) for r in rs) / N
    vacc = sum(v[r["id"]]["vis"] == visual(r["text"]) for r in rs) / N
    for tau in taus:
        fl = {r["id"]: v[r["id"]]["vis"] != t[r["id"]]["vis"] or t[r["id"]]["conf"] < tau for r in rs}
        sil = [r for r in rs if t[r["id"]]["vis"] != visual(r["text"]) and not fl[r["id"]]]
        print(f"{split} {main}+{voter.split('/')[-1]} {L} N={N} main_acc={acc:.4f} voter_acc={vacc:.4f} tau={tau}: silent={len(sil)} flag={sum(fl.values())/N:.4f}")
    k = {}
    for r in sil: k[r["kind"]] = k.get(r["kind"], 0) + 1
    print("   silent by kind (last tau):", k)
