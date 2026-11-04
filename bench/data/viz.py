"""Draw the labels of one page over its image, to eyeball box alignment.

usage: python -I bench/data/viz.py PAGE.json PAGE_IMAGE OUT.png
Lines red, words green, table cells blue, blocks orange. Uses `quad` when present (degraded pages).
"""
import json, sys
from PIL import Image, ImageDraw


def box(d, b, col, w=1):
    if len(b) == 8:
        d.polygon([(b[i], b[i + 1]) for i in range(0, 8, 2)], outline=col, width=w)
    else:
        d.rectangle(b, outline=col, width=w)


def main(js, img, out):
    p = json.load(open(js, encoding="utf-8"))
    im = Image.open(img).convert("RGB"); d = ImageDraw.Draw(im)
    for b in p.get("blocks", []):
        box(d, b.get("quad", b["bbox"]), (255, 150, 0), 2)
    for t in p.get("tables", []):
        for c in t["cells"]:
            box(d, c.get("quad", c["bbox"]), (0, 0, 255))
    for l in p.get("lines", []):
        box(d, l.get("quad", l["bbox"]), (255, 0, 0))
        for w in l.get("words", []):
            box(d, w.get("quad", w["bbox"]), (0, 170, 0))
    im.save(out)


if __name__ == "__main__":
    main(*sys.argv[1:4])
