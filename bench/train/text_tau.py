"""Text confidence calibration on DEVF (never gateB): per language, tau_text such that the candidate's devf
silent text rate (wrong, p_min >= tau) <= the base's at the app TAU 0.90; and tau0 = 0 devf silent. Then
report gateB text: silent count and flag rate at those taus."""
import json, sys
sys.path.insert(0, "/home/user/instaconvert/bench/train")
import gate_v3 as V
from synth.order import visual
D = "/home/user/ic-models/data/v3"; R = "/home/user/ic-models/deployed/runs"

def load(n, split):
    rd = {}
    for s in (split, f"{split}_vocab"):
        rd.update(V.reads_deployed_text(f"{R}/{n}_{s}.text.jsonl"))
    rows = V.load_rows(D, split)
    return [(r["lang"], rd[r["id"]]["vis"] != visual(r["text"]), rd[r["id"]]["conf"]) for r in rows]

def silent(items, L, tau):
    xs = [w for l, w, c in items if l == L and c >= tau and w]
    return len(xs), len([1 for l, w, c in items if l == L])

def flag_rate(items, L, tau):
    n = [c for l, w, c in items if l == L]
    return sum(c < tau for c in n) / max(1, len(n))

base_dev = load("base", "devf")
out = {}
for n in sys.argv[1:]:
    dev, gate = load(n, "devf"), load(n, "gateB")
    out[n] = {}
    for L in ("ar", "en"):
        target = silent(base_dev, L, 0.90)[0] / silent(base_dev, L, 0.90)[1]
        cands = sorted({c for l, w, c in dev if l == L} | {0.90})
        tau = next(t for t in cands if silent(dev, L, t)[0] / silent(dev, L, t)[1] <= target)
        wrongs = [c for l, w, c in dev if l == L and w]
        tau0 = min(1.0, (max(wrongs) + 1e-6)) if wrongs else 0.9
        g = {}
        for name, t in (("app_0.90", 0.90), ("tau_match_base", tau), ("tau_zero_devf", tau0)):
            s, N = silent(gate, L, t)
            g[name] = {"tau": round(t, 5), "gate_silent": s, "gate_n": N, "gate_flag_rate": round(flag_rate(gate, L, t), 4)}
        out[n][L] = g
        print(n, L, {k: (v["tau"], v["gate_silent"], v["gate_flag_rate"]) for k, v in g.items()})
json.dump(out, open("/home/user/instaconvert/bench/train/results/text_tau_gateB.json", "w"), indent=1)
