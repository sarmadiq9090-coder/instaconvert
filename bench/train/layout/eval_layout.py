"""Method-2 gate metrics + deterministic baselines (no model): what a trained layout model must beat.

Reading order: Kendall tau between predicted and true order of all text items (lines + table
cells), and the share of pages whose order is exactly right. Baselines:
  ltr_naive   rows top->bottom, items left->right (direction-blind, typical of LTR tools)
  dir_aware   rows top->bottom, items right->left on RTL pages
  xycut       recursive XY-cut (blocks/columns first), direction-aware
  oracle_blocks  true block boxes + XY-cut over blocks: the ceiling for a trained block detector
Table structure (oracle text boxes, borderless and bordered separately): a projection baseline
clusters cell text boxes into columns/rows by x/y overlap; score = share of tables whose
(row, col) assignment is exactly right, and pairwise same-column F1.

usage: python bench/train/layout/eval_layout.py PAGES_DIR [OUT.json]
"""
import json, sys
from collections import defaultdict


def items(p):
    its = [(l["bbox"], l["order"]) for b in p["blocks"] for l in b["lines"]]
    its += [(c["text_bbox"], c["order"]) for t in p["tables"] for c in t["cells"] if c["text_bbox"]]
    return its


def rows_of(its):
    its = sorted(its, key=lambda x: (x[0][1] + x[0][3]) / 2)
    rows = []
    for it in its:
        cy = (it[0][1] + it[0][3]) / 2
        if rows and abs(cy - rows[-1][0]) < 0.5 * (it[0][3] - it[0][1]):
            rows[-1][1].append(it)
        else:
            rows.append([cy, [it]])
    return [r[1] for r in rows]


def xycut(its, rtl, depth=0, gaps=None):
    """Recursive XY-cut: split on horizontal gaps (top->bottom), then on vertical gaps (columns,
    right->left on RTL pages); leaves are read row by row."""
    if len(its) <= 1 or depth > 8:
        return [o for _, o in sorted(its, key=lambda x: (x[0][1], -x[0][2] if rtl else x[0][0]))]
    h = sorted(x[0][3] - x[0][1] for x in its)[len(its) // 2]
    gy, gx = gaps or (0.9 * h, 2.0 * h)
    for axis in (1, 0):  # 1: y (rows of blocks), 0: x (columns)
        lo, hi = (1, 3) if axis == 1 else (0, 2)
        srt = sorted(its, key=lambda x: x[0][lo])
        groups, cur, end = [], [srt[0]], srt[0][0][hi]
        gap = gy if axis == 1 else gx
        for x in srt[1:]:
            if x[0][lo] - end > gap:
                groups.append(cur); cur = [x]
            else:
                cur.append(x)
            end = max(end, x[0][hi])
        groups.append(cur)
        if len(groups) > 1:
            if axis == 0 and rtl:
                groups = groups[::-1]
            return sum((xycut(g, rtl, depth + 1, gaps) for g in groups), [])
    out = []
    for r in rows_of(its):
        out += [o for _, o in sorted(r, key=lambda x: -x[0][2] if rtl else x[0][0])]
    return out


def by_blocks(p):
    """Upper bound for a layout DETECTOR: true block boxes (what PP-DocLayout is trained to find),
    blocks ordered by XY-cut, items inside a block read row by row (direction-aware)."""
    rtl = p["dir"] == "rtl"
    groups = [(b["bbox"], [(l["bbox"], l["order"]) for l in b["lines"]]) for b in p["blocks"] if b["type"] != "table"]
    groups += [(t["bbox"], [(c["text_bbox"], c["order"]) for c in t["cells"] if c["text_bbox"]]) for t in p["tables"]]
    order = xycut([(bb, k) for k, (bb, _) in enumerate(groups)], rtl, gaps=(0, 20))
    out = []
    for k in order:
        for r in rows_of(groups[k][1]):
            out += [o for _, o in sorted(r, key=lambda x: -x[0][2] if rtl else x[0][0])]
    return out


def predict(p, mode):
    if mode == "oracle_blocks":
        return by_blocks(p)
    if mode == "xycut":
        return xycut(items(p), p["dir"] == "rtl")
    rtl = p["dir"] == "rtl" and mode == "dir_aware"
    out = []
    for r in rows_of(items(p)):
        out += sorted(r, key=lambda x: -x[0][2] if rtl else x[0][0])
    return [o for _, o in out]


def kendall(pred):
    true = sorted(pred); pos = {o: i for i, o in enumerate(true)}
    seq = [pos[o] for o in pred]; n = len(seq)
    if n < 2:
        return 1.0
    c = d = 0
    for i in range(n):
        for j in range(i + 1, n):
            if seq[i] < seq[j]: c += 1
            else: d += 1
    return (c - d) / (c + d)


def clusters(cells, a, b):
    iv = sorted(((c["text_bbox"][a], c["text_bbox"][b], k) for k, c in enumerate(cells)))
    grp, cur, end = {}, -1, -1
    for x0, x1, k in iv:
        if x0 > end:
            cur += 1; end = x1
        else:
            end = max(end, x1)
        grp[k] = cur
    return grp


def table_scores(t):
    cells = [c for c in t["cells"] if c["text_bbox"]]
    gc = clusters(cells, 0, 2); gr = clusters(cells, 1, 3)
    tp = fp = fn = 0
    for i in range(len(cells)):
        for j in range(i + 1, len(cells)):
            same_t = cells[i]["c"] == cells[j]["c"]; same_p = gc[i] == gc[j]
            tp += same_t and same_p; fp += same_p and not same_t; fn += same_t and not same_p
    ok_c = all((gc[i] == gc[j]) == (cells[i]["c"] == cells[j]["c"]) for i in range(len(cells)) for j in range(i + 1, len(cells)))
    ok_r = all((gr[i] == gr[j]) == (cells[i]["r"] == cells[j]["r"]) for i in range(len(cells)) for j in range(i + 1, len(cells)))
    f1 = 2 * tp / max(1, 2 * tp + fp + fn)
    return ok_c and ok_r, f1


def main():
    d = sys.argv[1]
    pages = [json.loads(x) for x in open(f"{d}/pages.jsonl", encoding="utf-8")]
    R = defaultdict(lambda: defaultdict(list))
    for p in pages:
        for key in (p["lang"], f"{p['lang']}/{p['doc_type']}"):
            for mode in ("ltr_naive", "dir_aware", "xycut", "oracle_blocks"):
                pr = predict(p, mode)
                R[key][f"order_tau_{mode}"].append(kendall(pr))
                R[key][f"order_exact_{mode}"].append(pr == sorted(pr))
            for t in p["tables"]:
                ok, f1 = table_scores(t)
                k = "bordered" if t["bordered"] else "borderless"
                R[key][f"table_exact_{k}"].append(ok); R[key][f"col_pair_f1_{k}"].append(f1)
    res = {k: {m: round(sum(v) / len(v), 4) for m, v in sorted(ms.items())} | {"pages": sum(1 for p in pages if k in (p["lang"], f"{p['lang']}/{p['doc_type']}"))}
           for k, ms in sorted(R.items())}
    for k, v in res.items():
        print(k, json.dumps(v))
    if len(sys.argv) > 2:
        json.dump(res, open(sys.argv[2], "w"), indent=1)


if __name__ == "__main__":
    main()
