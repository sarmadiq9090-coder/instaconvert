# Score deployed-harness runs for the new agreement flags (`agr_ink_unread` = C,
# `agr_zero_fragment` = D, `agr_leading_zero` = F).
#
# usage: python -I bench/blank_cells/score.py LABELS RUN.jsonl [RUN2.jsonl ...]
# Runs come from ic-train's bench/train/deployed-harness with deployed-harness.patch applied (built
# in a worktree of this branch at tools/deployed-harness): it links every check the app links,
# records `Cell::ink` (layout::tight_ink on the cell; `--ink-pad N` adds paper around a tight
# detector crop first), keeps table- and document-level flags apart, and `--cur-none` builds the
# column with no currency, as the pipeline does. Blank set: --script indic --checks all --tight-ink.
# Line crops (indic_sel4): --script indic --checks all --ink-pad 4.
# A crop is accepted when no flag sits on its cell or row (table- and document-level flags of the
# one-cell document, and `cmp_blank_row`, are not counted: see ONE_CELL). "base" leaves C and D out, so their catches and costs show:
#   silent      accepted (base), with a value that is not the truth
#   caught_X    silent cells X flags;  cost_X  accepted correct cells X flags (false alarms)
#   joint_wrong both Indic readers return the same digits and the value is wrong
# Blank-cell sets (labels with "group"): the share of cells each check flags, per group/artifact.
import collections, json, re, sys
from decimal import Decimal, InvalidOperation

NEW = {"agr_ink_unread": "C", "agr_zero_fragment": "D", "agr_leading_zero": "F"}
# Row flags that only exist because the one-cell document's row is that one cell: a blank cell in a
# real table sits in a row with other text, so `cmp_blank_row` would not be raised there.
ONE_CELL = {"cmp_blank_row"}
IND = "٠١٢٣٤٥٦٧٨٩"


def digits(s):
    return "".join(str(IND.index(c)) if c in IND else c for c in (s or "") if c.isdigit() or c in IND)


def truth_ok(v, truth, kind):
    if not v:
        return False
    try:
        if kind == "amount":
            return v.get("t") == "money" and Decimal(v["minor"]) / (Decimal(10) ** int(v["scale"])) == Decimal(truth)
        if kind == "date":
            return v.get("iso") == truth
        return int(v.get("v")) == int(truth)
    except (InvalidOperation, ValueError, TypeError, KeyError):
        return False


def reasons(r):
    return {f["reason"] for f in r.get("flags", [])} - ONE_CELL


def score_set(labels, run):
    t = collections.Counter()
    for l in labels:
        r = run[l["id"]]
        rs = reasons(r)
        base = not (rs - set(NEW))
        ok = truth_ok(r.get("value"), l["truth"], l["kind"])
        t["cells"] += 1
        t["accepted_base"] += base
        t["auto_base"] += base and ok
        silent = base and not ok
        t["silent_base"] += silent
        t["silent_base_empty"] += silent and not (r.get("shown") or "").strip()
        for k, x in NEW.items():
            t[f"caught_{x}"] += silent and k in rs
            t[f"cost_{x}"] += base and ok and k in rs
            t[f"fires_{x}"] += k in rs
        new = not rs
        t["accepted_new"] += new
        t["silent_new"] += new and not ok
        ia, ib = r.get("indic_a") or {}, r.get("indic_b") or {}
        da, db = digits(ia.get("raw")), digits(ib.get("raw"))
        joint = bool(da) and da == db and not ok
        t["joint_wrong"] += joint
        t["joint_wrong_accepted"] += joint and base
    return dict(t)


def score_blank(labels, run):
    out = collections.defaultdict(collections.Counter)
    for l in labels:
        r = run[l["id"]]
        rs = reasons(r)
        shown = bool((r.get("shown") or "").strip())
        # What the cell shows is right: nothing for a blank cell, the value 0 for a zero.
        right = not shown if l["group"] == "blank" else truth_ok(r.get("value"), "0", "amount")
        alone = not (rs - set(NEW))  # no other flag: C or D is the only thing that stops it
        for key in ("all", f"group:{l['group']}", f"artifact:{l['group']}/{l['artifact']}", f"text:{l['group']}/{l['text']}"):
            c = out[key]
            c["cells"] += 1
            c["ink"] += r.get("ink") is not None
            c["read_nonempty"] += bool((r.get("shown") or "").strip())
            c["flagged_any"] += bool(rs)
            for k, x in NEW.items():
                c[f"fires_{x}"] += k in rs
                # False alarm: the only flag on a cell that shows the right thing (blank, or 0).
                # Catch: the only flag on a cell that shows something wrong (an invented 0, a 5).
                c[f"false_alarm_{x}"] += k in rs and alone and right
                c[f"catch_{x}"] += k in rs and alone and not right
            c["fires_C_or_D"] += bool(rs & set(NEW))
            c["accepted_base_right"] += alone and right
            # A blank cell read as a number with no flag would be a silent invented number.
            if l["group"] == "blank":
                c["invented_silent"] += bool((r.get("shown") or "").strip()) and not rs
            else:
                c["zero_ok"] += truth_ok(r.get("value"), "0", "amount")
                c["zero_ok_accepted_base"] += truth_ok(r.get("value"), "0", "amount") and not (rs - set(NEW))
    return {k: dict(v) for k, v in sorted(out.items())}


def main():
    labels = [json.loads(x) for x in open(sys.argv[1], encoding="utf-8")]
    blank = "group" in labels[0]
    res = {}
    for p in sys.argv[2:]:
        run = {j["id"]: j for j in (json.loads(x) for x in open(p, encoding="utf-8"))}
        res[re.sub(r".*[\\/]", "", p)] = score_blank(labels, run) if blank else score_set(labels, run)
    sys.stdout.reconfigure(encoding="utf-8")
    print(json.dumps(res, ensure_ascii=False, indent=1))


if __name__ == "__main__":
    main()
