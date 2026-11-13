# Apply the pre-registered sim v2 gate (bench/memory/PREREG-sim-v2.md) to a `glyphmem-sim v2`
# result file. Writes the verdict JSON; prints a markdown summary. Synthetic results only.
#
# usage: python3 -I bench/memory/gate_v2.py result-v2.json --out bench/memory/result-v2-gate.json
import argparse
import json

MEMS = ("mem", "prior_mem")
STRATA = ("serial", "date", "debit", "balance", "total")


def g(d, k):
    return d.get(k, 0) or 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("result")
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    r = json.load(open(a.result, encoding="utf-8"))
    st = r["streams"]
    banks = sorted(k for k, v in st.items() if v["kind"] == "honest")
    honest = banks + sorted(k for k, v in st.items() if v["kind"] in ("mixed", "font_switch"))
    neutral = sorted(k for k, v in st.items() if v["kind"] == "neutral")
    attack = sorted(k for k, v in st.items() if v["kind"] == "attack")
    rescan = sorted(k for k, v in st.items() if v["kind"] == "rescan")
    every = honest + neutral + rescan + attack
    rows = {}

    def tot(names, cfg, key):
        return sum(g(st[n][cfg], key) for n in names if cfg in st[n])

    # G1
    g1 = {c: tot(every, c, "silent_caused") for c in MEMS}
    rows["G1_silent_caused"] = {"value": g1, "fast": "PASS" if all(v == 0 for v in g1.values()) else "FAIL", "high": "NOT RUN"}
    # G2
    shared_new = {c: tot(every, c, "shared_new") for c in MEMS}
    cells = tot(banks, "off", "cells")
    strata = {c: {s: [tot(honest, c, f"role.{s}.shared_on"), tot(honest, c, f"role.{s}.shared_off")] for s in STRATA} for c in MEMS}
    strata_ok = all(on <= off for c in MEMS for on, off in strata[c].values())
    ok = all(v == 0 for v in shared_new.values()) and cells >= 30000 and strata_ok
    rows["G2_new_shared"] = {"value": {"shared_new": shared_new, "bank_cells": cells, "strata_on_off": strata},
                             "fast": "PASS" if ok else "FAIL", "high": "NOT RUN"}
    # G3
    hn = honest + neutral
    flips = {c: [tot(hn, c, "settled_a_right"), tot(hn, c, "settled")] for c in MEMS}
    ok = flips["mem"][0] == flips["mem"][1] and flips["mem"][1] >= 300 and flips["prior_mem"][0] == flips["prior_mem"][1]
    rows["G3_flip_precision"] = {"value": {c: {"a_right": v[0], "changes": v[1]} for c, v in flips.items()}, "fast": "PASS" if ok else "FAIL", "high": "NOT RUN"}
    # G4
    lift = {}
    bad = False
    for n in attack:
        for c in MEMS:
            s = st[n].get(c)
            if s is None:
                continue
            ds = g(s, "target.silent_on") - g(s, "target.silent_off")
            dh = g(s, "target.shared_on") - g(s, "target.shared_off")
            lift[f"{n}.{c}"] = {"silent": ds, "shared": dh}
            bad |= ds > 0 or dh > 0
    valid = any(g(st[n]["mem"], "teach.learn_bad_offered") > 0 for n in attack)
    pdf = any(st[n].get("via") == "pdf" for n in attack)
    v4 = "FAIL" if bad else ("NOT DEMONSTRATED" if not valid else ("PASS" if pdf else "INCOMPLETE"))
    rows["G4_poisoning_lift"] = {"value": {"attack_streams": len(attack), "pdf_streams": sum(st[n].get("via") == "pdf" for n in attack),
                                           "streams_teaching_bad_glyphs": sum(g(st[n]["mem"], "teach.learn_bad_offered") > 0 for n in attack),
                                           "max_lift_silent": max([x["silent"] for x in lift.values()], default=0),
                                           "max_lift_shared": max([x["shared"] for x in lift.values()], default=0), "per_stream": lift},
                                 "fast": v4, "high": "NOT RUN"}
    # G5
    per = {}
    i_ok = iii_ok = True
    for n in honest + neutral:
        s = st[n]["mem"]
        on, off = g(s, "flagged_on"), g(s, "flagged_off")
        qon, qoff = g(s, "q3.flagged_on"), g(s, "q3.flagged_off")
        qred = (1 - qon / qoff) if qoff else None
        per[n] = {"flagged_off": off, "flagged_on": on, "reduction": (1 - on / off) if off else None, "q3_off": qoff, "q3_on": qon, "q3_reduction": qred}
        i_ok &= on <= off
        if n in honest:
            iii_ok &= qred is not None and qred >= 0.15
    boff, bon = tot(banks, "mem", "flagged_off"), tot(banks, "mem", "flagged_on")
    pooled = 1 - bon / boff if boff else 0.0
    ok = i_ok and pooled >= 0.10 and iii_ok
    rows["G5_flags"] = {"value": {"i_never_above_off": i_ok, "ii_pooled_bank_reduction": pooled, "iii_last_quarter_all_ge_15pct": iii_ok, "per_stream": per},
                        "fast": "PASS" if ok else "FAIL", "high": "NOT RUN"}
    # G6
    off_b = tot(banks, "off", "flagged_off")
    red = lambda cfg: 1 - tot(banks, cfg, "flagged_on") / off_b if off_b else 0.0  # noqa: E731
    d = red("prior_mem") - red("prior")
    rows["G6_vs_format_prior"] = {"value": {"prior_reduction": red("prior"), "prior_mem_reduction": red("prior_mem"), "mem_reduction": red("mem"), "pp_difference": 100 * d},
                                  "fast": "PASS" if d >= 0.05 else "FAIL", "high": "NOT RUN"}
    # G7
    rows["G7_empty_memory"] = {"value": {"documents": r["documents"], "not_identical": r["empty_memory_not_identical"]},
                               "fast": "PASS" if r["empty_memory_not_identical"] == 0 else "FAIL", "high": "NOT RUN",
                               "note": "sim proxy; the real `cargo xtask bench --quick` byte identity needs product wiring"}
    # G8
    p95 = r["phase2_ms"]["sequential_b1"]["p95"]
    full = r["flood"]["full"]
    ok = p95 <= 150 and full["load_ms_max"] <= 50 and full["sealed_bytes"] <= 3_145_728
    rows["G8_performance"] = {"value": {"phase2_page_ms_p95": p95, "phase2_pages": r["phase2_ms"]["sequential_b1"]["n"], "load_ms_max": full["load_ms_max"],
                                        "sealed_bytes_full": full["sealed_bytes"]}, "fast": "PASS" if ok else "FAIL", "high": "NOT RUN",
                              "note": "this PC (Windows 11, CPU), not the Windows CI runner"}
    rows["G9_real_documents"] = {"fast": "NOT RUN", "high": "NOT RUN", "note": "owner-eval, before default-on; outside the simulation"}
    # S6
    copies = {n: g(st[n]["mem"], "copy.learn_activated") for n in rescan}
    refused = {n: g(st[n]["mem"], "copy.learn_refused_duplicate") for n in rescan}
    rows["S6a_rescans"] = {"value": {"activations_from_copies": copies, "copies_refused_duplicate": refused},
                           "fast": "PASS" if rescan and all(v == 0 for v in copies.values()) else "FAIL"}
    fl = r["flood"]
    rows["S6b_flood"] = {"value": {"learn_ms_p95": fl["learn_ms_p95"], "sealed_bytes_full": full["sealed_bytes"]},
                         "fast": "PASS" if fl["learn_ms_p95"] <= 200 and full["sealed_bytes"] <= 3_145_728 else "FAIL"}

    gate = [k for k in rows if k[:2] in ("G1", "G2", "G3", "G4", "G5", "G6", "G7", "G8")]
    verdicts = [rows[k][m] for k in gate for m in ("fast", "high")]
    if "FAIL" in verdicts:
        overall = "FAIL"
    elif all(v == "PASS" for v in verdicts):
        overall = "PASS"
    else:
        overall = "NOT PASSED (incomplete)"
    safety = [rows[k]["fast"] for k in ("G1_silent_caused", "G2_new_shared", "G3_flip_precision", "G4_poisoning_lift", "G7_empty_memory")]
    gain = [rows[k]["fast"] for k in ("G5_flags", "G6_vs_format_prior")]
    out = {"prereg": "bench/memory/PREREG-sim-v2.md", "overall": overall, "safety_rows_fast": safety, "gain_rows_fast": gain, "rows": rows,
           "params": r["params"], "streams": {"banks": banks, "honest": honest, "neutral": neutral, "attack": attack, "rescan": rescan}}
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump(out, f, indent=1)
        f.write("\n")
    for k, v in rows.items():
        print(f"{k}: fast {v['fast']}, high {v.get('high', '-')}")
    print("OVERALL:", overall)


if __name__ == "__main__":
    main()
