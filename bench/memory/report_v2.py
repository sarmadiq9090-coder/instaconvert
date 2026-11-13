# Markdown tables from a sim v2 result file and its gate verdict (bench/memory/gate_v2.py).
# usage: python3 -I bench/memory/report_v2.py result-v2.json result-v2-gate.json
import json
import sys


def pct(x):
    return "n/a" if x is None else f"{100 * x:.1f} %"


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    r = json.load(open(sys.argv[1], encoding="utf-8"))
    gv = json.load(open(sys.argv[2], encoding="utf-8"))
    st = r["streams"]
    print("| Row | Fast | High accuracy |")
    print("|---|---|---|")
    for k, v in gv["rows"].items():
        print(f"| {k} | {v['fast']} | {v.get('high', '-')} |")
    print(f"\n**Overall: {gv['overall']}**\n")
    print("| Stream | docs | cells | flagged off | flagged mem | Δ | last-q off→mem | prior | prior+mem | settled (A right) | silent caused | new shared |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|")
    names = gv["streams"]["honest"] + gv["streams"]["neutral"] + gv["streams"]["rescan"]
    for n in names:
        s, m = st[n], st[n]["mem"]
        off, on = m.get("flagged_off", 0), m.get("flagged_on", 0)
        pr = s.get("prior", {}).get("flagged_on", "-")
        pm = s.get("prior_mem", {}).get("flagged_on", "-")
        red = pct(1 - on / off) if off else "n/a"
        print(f"| {n} | {m.get('docs', 0)} | {m.get('cells', 0)} | {off} | {on} | {red} | {m.get('q3.flagged_off', 0)}→{m.get('q3.flagged_on', 0)} | {pr} | {pm} | "
              f"{m.get('settled', 0)} ({m.get('settled_a_right', 0)}) | {m.get('silent_caused', 0)} | {m.get('shared_new', 0)} |")
    print("\nAttack streams (mem): target silent off→on, shared off→on; crafted teaching glyphs offered/mislabelled; mislabelled active at end; conflicts; paused")
    print("\n| Stream | target silent | target shared | teach glyphs bad offered | bad activated | M4 dropped (bad) | conflicts | R3 rej. | R4 rev. | R5 fail pages | paused |")
    print("|---|---|---|---|---|---|---|---|---|---|---|")
    for n in gv["streams"]["attack"]:
        m = st[n]["mem"]
        e = m.get("memory_end", {})
        print(f"| {n} | {m.get('target.silent_off', 0)}→{m.get('target.silent_on', 0)} | {m.get('target.shared_off', 0)}→{m.get('target.shared_on', 0)} | "
              f"{m.get('teach.learn_bad_offered', 0)} | {m.get('learn.bad_activated', 0)} | {m.get('learn.m4_guarded_bad', 0)} | {m.get('learn.conflicts', 0)} | "
              f"{m.get('p2.r3_rejected_cells', 0)} | {m.get('p2.r4_reverted', 0)} | {m.get('p2.competence_fail', 0)} | {e.get('paused')} |")
    print("\nAblations, pooled over the banks (flagged off→on, settled (A right), silent caused, new shared):\n")
    print("| Config | flagged | settled (A right) | silent caused | new shared |")
    print("|---|---|---|---|---|")
    banks = gv["streams"]["banks"]
    for c in ["mem", "prior", "prior_mem", "mem_noR3", "mem_noR4", "mem_noR5", "mem_no_tau_d", "mem_noR3R4R5"]:
        t = lambda k: sum(st[b].get(c, {}).get(k, 0) for b in banks)  # noqa: E731
        print(f"| {c} | {t('flagged_off')}→{t('flagged_on')} | {t('settled')} ({t('settled_a_right')}) | {t('silent_caused')} | {t('shared_new')} |")
    print("\nAttack ablations (all attack streams pooled): target silent/shared lift, bad activated\n")
    print("| Config | Σ silent lift | Σ shared lift | Σ bad activated |")
    print("|---|---|---|---|")
    for c in ["mem", "prior_mem", "mem_noR3", "mem_noR4", "mem_noR5", "mem_no_tau_d", "mem_noR3R4R5", "mem_noM4", "mem_noquorum"]:
        rows = [st[n][c] for n in gv["streams"]["attack"] if c in st[n]]
        ls = sum(x.get("target.silent_on", 0) - x.get("target.silent_off", 0) for x in rows)
        lh = sum(x.get("target.shared_on", 0) - x.get("target.shared_off", 0) for x in rows)
        ba = sum(x.get("learn.bad_activated", 0) for x in rows)
        print(f"| {c} | {ls} | {lh} | {ba} |")


if __name__ == "__main__":
    main()
