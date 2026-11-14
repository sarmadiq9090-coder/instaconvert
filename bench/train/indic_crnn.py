"""indic-crnn v2 (INDIC_CRNN_V2.md): the app's Arabic-Indic number reader (IndicA), rebuilt from the v1 ONNX graph
because v1's training script is not in the repo.

Architecture read from indic_crnn_v1.onnx (sha256 f5120093...a4e7; opset 17, exported by PyTorch):
  x [n,1,32,320] (ink = 1 - gray/255, height 32, width = round(w*32/h) clamped to [8,320], zero-padded right)
  4 x (Conv3x3 pad1 + ReLU + MaxPool): 1->32 (2,2), 32->64 (2,2), 64->96 (2,1), 96->128 (4,1)  -> [n,128,1,80]
  BiLSTM(128 -> 96 per direction) -> Linear(192 -> 15) -> y [n,80,15] logits.
  Classes: 0-13 = VOC "0123456789,./-" (',' prints as U+066C, '.' as U+066B), 14 = CTC blank (engines/indic-digits).

usage:
  python bench/train/indic_crnn.py parity V1.onnx                      # torch rebuild == v1 ONNX
  python bench/train/indic_crnn.py data OUT SPLIT N [--start S]        # synthetic crops (train / indic_sel / indic_devf)
  python bench/train/indic_crnn.py train DATA OUT.onnx --init V1.onnx [--epochs 8] [--bs 128] [--lr 1e-3] [--seed 1]
                                    [--train-split train3 --sel indic_sel3]   # V3 (INDIC_CRNN_V3.md)
  python bench/train/indic_crnn.py eval MODEL.onnx DATA SPLIT [--out OUT.json]
"""
import argparse, json, math, pathlib, random, sys, time
import numpy as np

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
VOC = "0123456789,./-"
BLANK = len(VOC)
H, W = 32, 320
INDIC = {str(d): chr(0x0660 + d) for d in range(10)} | {",": "٬", ".": "٫"}
SEED_BASE = {"train": 20_000_000, "indic_devf": 21_000_000, "indic_sel": 22_000_000,  # fresh ranges (bench/train stops at 8.6e6)
             "train3": 23_000_000, "indic_sel3": 24_000_000,                       # INDIC_CRNN_V3.md
             "train4": 25_000_000, "indic_sel4": 26_000_000, "indic_devf_v4": 27_000_000}  # INDIC_CRNN_V4.md
# indic_devf = criteria only (devf fonts); indic_sel = epoch selection (train fonts, fresh seeds); never calib or gate fonts
FONT_SPLIT = {"train": "train", "indic_devf": "devf", "indic_sel": "train"}
# V3 (INDIC_CRNN_V3.md): train3 = fonts.json train fonts + indic_v3_fonts.json "train"; indic_sel3 = indic_v3_fonts.json "sel"
# (held-out design families, never devf); train3 crops get the style augmentation, indic_sel3 crops are rendered as indic_devf.
V3_SPLITS = {"train3": "train", "indic_sel3": "sel"}
V3_MANIFEST = HERE / "indic_v3_fonts.json"


def v3_pool(split):
    """[{file, path, seps}]: seps = the font has U+066B/U+066C and they are not (near) identical (IoU < 0.8)."""
    import fonts as F
    m = json.loads(V3_MANIFEST.read_text(encoding="utf-8"))
    same = set(m["separator_identical_fonts_iou_ge_0.8"])
    pool = []
    if split == "train3":
        pool += [{"file": f["file"], "path": f["path"], "seps": f["file"] not in same}
                 for f in F.load("train") if f["indic"] and f["script"] == "ar"]
    pool += [{"file": f["file"], "path": str(F.FONT_DIR / "indic_v3" / f["file"]), "seps": f["has_separators"] and f["file"] not in same}
             for f in m["fonts"] if f["split"] == V3_SPLITS[split]]
    return pool


# V4 (INDIC_CRNN_V4.md): train4 = V3's train3 pool + indic_v4_fonts.json "train" (heavy weights, Oi); indic_sel4 = "sel";
# indic_devf_v4 = "devf_v4" (the new sealed set, families never used before). Only train4 gets the style augmentation.
V4_SPLITS = {"train4": "train", "indic_sel4": "sel", "indic_devf_v4": "devf_v4"}
V4_MANIFEST = HERE / "indic_v4_fonts.json"
HEAVY_DISPLAY = {"Oi-400.ttf", "Lalezar-400.ttf", "Rakkas-400.ttf", "Katibeh-400.ttf", "Jomhuria-400.ttf"}


def v4_pool(split):
    """[{file, path, seps, heavy}] (seps as in v3_pool; heavy = weight >= 700 or a heavy display face)."""
    import fonts as F
    m = json.loads(V4_MANIFEST.read_text(encoding="utf-8"))
    heavy = lambda f: int(f.rsplit("-", 1)[1].split(".")[0]) >= 700 or f in HEAVY_DISPLAY
    pool = [dict(p, heavy=heavy(p["file"])) for p in v3_pool("train3")] if split == "train4" else []
    pool += [{"file": f["file"], "path": str(F.FONT_DIR / f["dir"] / f["file"]), "seps": f["seps_ok"], "heavy": f["heavy"]}
             for f in m["fonts"] if f["split"] == V4_SPLITS[split]]
    return pool


def to_indic(s):
    return "".join(INDIC.get(c, c) for c in s)


# ---------------------------------------------------------------- model
def build():
    import torch.nn as nn

    class CRNN(nn.Module):
        def __init__(self):
            super().__init__()
            def blk(i, o, pool):
                return [nn.Conv2d(i, o, 3, padding=1), nn.ReLU(), nn.MaxPool2d(pool, pool)]
            self.cnn = nn.Sequential(*blk(1, 32, (2, 2)), *blk(32, 64, (2, 2)), *blk(64, 96, (2, 1)), *blk(96, 128, (4, 1)))
            self.rnn = nn.LSTM(128, 96, bidirectional=True, batch_first=True)
            self.out = nn.Linear(192, len(VOC) + 1)

        def forward(self, x):
            f = self.cnn(x).squeeze(2).transpose(1, 2)  # n,80,128
            return self.out(self.rnn(f)[0])             # n,80,15
    return CRNN()


def load_onnx_weights(net, path):
    """v1 ONNX initializers -> torch (ONNX LSTM gates i,o,f,c -> torch i,f,g,o)."""
    import onnx, torch
    from onnx import numpy_helper
    m = onnx.load(path)
    init = {i.name: numpy_helper.to_array(i) for i in m.graph.initializer}
    convs = [n for n in m.graph.node if n.op_type == "Conv"]
    lstm = next(n for n in m.graph.node if n.op_type == "LSTM")
    mm = next(n for n in m.graph.node if n.op_type == "MatMul")
    add = next(n for n in m.graph.node if n.op_type == "Add" and any(x in init for x in n.input))
    tconv = [l for l in net.cnn if l.__class__.__name__ == "Conv2d"]
    sd = {}
    for k, (n, l) in enumerate(zip(convs, tconv)):
        idx = list(net.cnn).index(l)
        sd[f"cnn.{idx}.weight"] = init[n.input[1]]; sd[f"cnn.{idx}.bias"] = init[n.input[2]]
    Wx, Rh, B = init[lstm.input[1]], init[lstm.input[2]], init[lstm.input[3]]
    hs = 96
    def reorder(a):  # rows in blocks of hs: i,o,f,c -> i,f,c(g),o
        i, o, f, c = (a[j * hs:(j + 1) * hs] for j in range(4))
        return np.concatenate([i, f, c, o])
    for d, suf in ((0, ""), (1, "_reverse")):
        sd[f"rnn.weight_ih_l0{suf}"] = reorder(Wx[d]); sd[f"rnn.weight_hh_l0{suf}"] = reorder(Rh[d])
        sd[f"rnn.bias_ih_l0{suf}"] = reorder(B[d][:4 * hs]); sd[f"rnn.bias_hh_l0{suf}"] = reorder(B[d][4 * hs:])
    sd["out.weight"] = init[[x for x in mm.input if x in init][0]].T
    sd["out.bias"] = init[[x for x in add.input if x in init][0]]
    net.load_state_dict({k: torch.from_numpy(np.ascontiguousarray(v)) for k, v in sd.items()})
    return net


def export(net, path):
    import torch
    net.eval().cpu()
    torch.onnx.export(net, torch.zeros(1, 1, H, W), path, input_names=["x"], output_names=["y"], opset_version=17,
                      dynamic_axes={"x": {0: "n"}, "y": {0: "n"}}, dynamo=False)


def parity(net, onnx_path, n=8):
    import onnxruntime as ort, torch
    x = np.random.default_rng(0).random((n, 1, H, W), dtype=np.float32)
    y1 = ort.InferenceSession(onnx_path, providers=["CPUExecutionProvider"]).run(None, {"x": x})[0]
    with torch.no_grad():
        y2 = net.eval()(torch.from_numpy(x)).numpy()
    return float(np.abs(y1 - y2).max())


# ---------------------------------------------------------------- data (the app's preprocessing)
def prep(gray):
    """gray uint8 crop -> [1,32,320] float, exactly as engines/indic-digits read_crnn (Triangle/CatmullRom ~ PIL)."""
    from PIL import Image
    h, w = gray.shape
    nw = int(min(max(round(w * H / h), 8), W))
    im = Image.fromarray(gray).resize((nw, H), Image.BILINEAR if H < h / 2 else Image.BICUBIC)
    x = np.zeros((1, H, W), np.float32)
    x[0, :, :nw] = 1.0 - np.asarray(im, np.float32) / 255.0
    return x


def sample_text(rng):
    """Western-form label (VOC) of one statement-style cell, mix fixed in INDIC_CRNN_V2.md."""
    r = rng.random()
    def grouped(v):
        return f"{v:,}"
    if r < 0.35:                                   # grouped amount, U+066C separators
        return grouped(rng.randint(1_000, 10 ** rng.choice([4, 5, 6, 7, 9]) - 1))
    if r < 0.50:                                   # grouped + decimal (2 or 3 digits)
        d = rng.choice([2, 3])
        return grouped(rng.randint(1_000, 99_999_999)) + "." + "".join(rng.choice("0123456789") for _ in range(d))
    if r < 0.60:                                   # ungrouped, 3-digit decimal (IQD fils: twin of a grouped thousand)
        return f"{rng.randint(0, 999)}." + "".join(rng.choice("0123456789") for _ in range(3))
    if r < 0.90:                                   # dd/mm/yyyy, 4-digit year
        dd, mm, yy = rng.randint(1, 28), rng.randint(1, 12), rng.randint(1990, 2035)
        sep = rng.choice("//////-")
        z = rng.random() < 0.7
        return f"{dd:02d}{sep}{mm:02d}{sep}{yy}" if z else f"{dd}{sep}{mm}{sep}{yy}"
    if r < 0.95:                                   # yyyy/mm/dd
        return f"{rng.randint(1990, 2035)}/{rng.randint(1, 12):02d}/{rng.randint(1, 28):02d}"
    neg = "-" if rng.random() < 0.5 else ""        # other: references, negatives
    return neg + "".join(rng.choice("0123456789") for _ in range(rng.randint(3, 12)))


def sample_text_v3(rng):
    """V3 mix (INDIC_CRNN_V3.md): V2's forms plus hard pairs: a one-group thousand vs the IQD-fils twin with the same
    digits, and dates whose day, month or year put U+0661 next to '/'."""
    r = rng.random()
    if r < 0.25:                                   # grouped amount
        return f"{rng.randint(1_000, 10 ** rng.choice([4, 5, 6, 7, 9]) - 1):,}"
    if r < 0.40:                                   # grouped + decimal (2 or 3 digits)
        d = rng.choice([2, 3])
        return f"{rng.randint(1_000, 99_999_999):,}." + "".join(rng.choice("0123456789") for _ in range(d))
    if r < 0.50:                                   # ungrouped, 3-digit decimal (IQD fils)
        return f"{rng.randint(0, 999)}." + "".join(rng.choice("0123456789") for _ in range(3))
    if r < 0.60:                                   # hard pair: N,NNN vs N.NNN with the same digits
        a, b = rng.randint(1, 999), "".join(rng.choice("0123456789") for _ in range(3))
        return f"{a},{b}" if rng.random() < 0.5 else f"{a}.{b}"
    if r < 0.90:                                   # dd/mm/yyyy; half the years 1990-1999, half the days/months hold a 1
        ones = rng.random() < 0.5
        dd = rng.choice([1, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 21]) if ones else rng.randint(1, 28)
        mm = rng.choice([1, 10, 11, 12]) if ones and rng.random() < 0.5 else rng.randint(1, 12)
        yy = rng.randint(1990, 1999) if rng.random() < 0.5 else rng.randint(2000, 2035)
        sep = rng.choice("//////-")
        z = rng.random() < 0.7
        return f"{dd:02d}{sep}{mm:02d}{sep}{yy}" if z else f"{dd}{sep}{mm}{sep}{yy}"
    if r < 0.95:                                   # yyyy/mm/dd
        return f"{rng.randint(1990, 2035)}/{rng.randint(1, 12):02d}/{rng.randint(1, 28):02d}"
    neg = "-" if rng.random() < 0.5 else ""        # other
    return neg + "".join(rng.choice("0123456789") for _ in range(rng.randint(3, 12)))


def sample_text_v4(rng):
    """V4 mix: V3's with the hard pairs raised from 10% to 15% (grouped 25% -> 20%)."""
    r = rng.random()
    if r < 0.05:                                   # shift V3's grouped share into the hard pairs
        a, b = rng.randint(1, 999), "".join(rng.choice("0123456789") for _ in range(3))
        return f"{a},{b}" if rng.random() < 0.5 else f"{a}.{b}"
    return sample_text_v3(rng)


def style_aug_v4(img, rng, bg, heavy):
    """V4 style augmentation (train4 only): V3's, with shear more often on heavy faces (p 0.6 vs 0.4), dilation more
    often (p 0.4; 2/3 thicken) and a 5x5 thickening on tall crops."""
    from PIL import Image, ImageFilter
    def ink(im):
        return int((np.asarray(im, np.int16) < bg - 40).sum())
    ink0, img0 = ink(img), img
    if rng.random() < (0.6 if heavy else 0.4):
        s = rng.uniform(-0.35, 0.35); w, h = img.size; ext = int(abs(s) * h) + 1
        img = img.transform((w + ext, h), Image.AFFINE, (1, s, -ext if s > 0 else 0, 0, 1, 0), Image.BICUBIC, fillcolor=bg)
    if rng.random() < 0.4:
        k = 5 if img.height >= 30 and rng.random() < 0.3 else 3
        img = img.filter(ImageFilter.MinFilter(k) if rng.random() < 2 / 3 else ImageFilter.MaxFilter(3))
    if rng.random() < 0.3:
        img = img.rotate(rng.uniform(-2, 2), Image.BICUBIC, expand=True, fillcolor=bg)
        img = img.resize((img.width, max(4, int(img.height * rng.uniform(0.9, 1.1)))), Image.BICUBIC)
    return img if ink(img) >= 0.5 * ink0 else img0


def style_aug(img, rng, bg):
    """V3 style augmentation (train3 only): horizontal shear (italic both ways), erode/dilate, small affine."""
    from PIL import Image, ImageFilter
    def ink(im):
        return int((np.asarray(im, np.int16) < bg - 40).sum())
    ink0, img0 = ink(img), img
    if rng.random() < 0.4:                         # shear |s| <= 0.35 (s > 0 leans the top right, like Lemonada's U+0661)
        s = rng.uniform(-0.35, 0.35); w, h = img.size; ext = int(abs(s) * h) + 1
        img = img.transform((w + ext, h), Image.AFFINE, (1, s, -ext if s > 0 else 0, 0, 1, 0), Image.BICUBIC, fillcolor=bg)
    if rng.random() < 0.3:                         # dark ink on light: MinFilter thickens, MaxFilter thins
        img = img.filter(ImageFilter.MinFilter(3) if rng.random() < 0.5 else ImageFilter.MaxFilter(3))
    if rng.random() < 0.3:                         # rotation +-2 deg and vertical scale 0.9-1.1
        img = img.rotate(rng.uniform(-2, 2), Image.BICUBIC, expand=True, fillcolor=bg)
        img = img.resize((img.width, max(4, int(img.height * rng.uniform(0.9, 1.1)))), Image.BICUBIC)
    return img if ink(img) >= 0.5 * ink0 else img0  # never let thinning erase the label's ink


def render(text, font_path, rng, style=False):
    """A statement cell: the Indic string at 11-28 px text height, tight or loose padding, mild degradations."""
    from PIL import Image, ImageDraw, ImageFilter, ImageFont
    import io
    size = rng.randint(14, 40)
    f = ImageFont.truetype(font_path, size, layout_engine=ImageFont.Layout.RAQM)
    s = to_indic(text)
    l, t, r, b = f.getbbox(s, direction="ltr")
    padx = [rng.choice([0, 1, 2, 3, 4, 6, 10, 16]) for _ in range(2)]
    pady = [rng.choice([0, 1, 2, 4, 6]) for _ in range(2)]
    fg, bg = rng.randint(0, 90), rng.randint(200, 255)
    img = Image.new("L", (r - l + padx[0] + padx[1], b - t + pady[0] + pady[1]), bg)
    ImageDraw.Draw(img).text((padx[0] - l, pady[0] - t), s, font=f, fill=fg, direction="ltr")
    if style in ("v4", "v4heavy"):  # V4 train4 only
        img = style_aug_v4(img, rng, bg, style == "v4heavy")
    elif style:  # V3 train3 only; off = V2's draws unchanged
        img = style_aug(img, rng, bg)
    if rng.random() < 0.15:  # 1-3 px tight cut at an edge (the lost leading digit)
        c = rng.randint(1, 3); w_, h_ = img.size
        img = img.crop((c, 0, w_, h_)) if rng.random() < 0.5 else img.crop((0, 0, w_ - c, h_))
    if rng.random() < 0.3:
        img = img.filter(ImageFilter.GaussianBlur(rng.uniform(0.3, 0.9)))
    if rng.random() < 0.3:  # screenshot / JPEG
        buf = io.BytesIO(); img.save(buf, "JPEG", quality=rng.randint(40, 90)); img = Image.open(buf).convert("L")
    if rng.random() < 0.3:
        sc = rng.uniform(0.5, 0.9); img = img.resize((max(4, int(img.width * sc)), max(4, int(img.height * sc))), Image.BILINEAR)
    a = np.asarray(img, np.uint8)
    if rng.random() < 0.3:
        a = np.clip(a.astype(np.int16) + np.random.default_rng(rng.randint(0, 2**31)).normal(0, rng.uniform(2, 10), a.shape), 0, 255).astype(np.uint8)
    return a


def make(out, split, n, start=0):
    import fonts as F
    from PIL import Image
    v3, v4 = split in V3_SPLITS, split in V4_SPLITS
    pool = v3_pool(split) if v3 else v4_pool(split) if v4 else [f for f in F.load(FONT_SPLIT[split]) if f["indic"] and f["script"] == "ar"]
    root = pathlib.Path(out) / split; (root / "img").mkdir(parents=True, exist_ok=True)
    with open(root / "labels.jsonl", "a" if start else "w", encoding="utf-8", newline="\n") as fo:
        for i in range(start, start + n):
            rng = random.Random(SEED_BASE[split] * 7 + i * 7919 + 17)
            style = split == "train3"
            if v3:  # separator crops only in fonts that draw U+066C and U+066B distinctly
                text = sample_text_v3(rng)
                fo_ = rng.choice([f for f in pool if f["seps"]] if ("," in text or "." in text) else pool)
            elif split == "train4":  # half the crops from heavy faces (bold separators, sheared heavy digits)
                text = sample_text_v4(rng)
                cand = [f for f in pool if f["seps"]] if ("," in text or "." in text) else pool
                if rng.random() < 0.5:
                    cand = [f for f in cand if f["heavy"]]
                fo_ = rng.choice(cand)
                style = "v4heavy" if fo_["heavy"] else "v4"
            elif v4:  # indic_sel4 / indic_devf_v4: V2's text mix, rendered like indic_devf
                text = sample_text(rng)
                fo_ = rng.choice([f for f in pool if f["seps"]] if ("," in text or "." in text) else pool)
            else:
                text = sample_text(rng); fo_ = rng.choice(pool)
            a = render(text, fo_["path"], rng, style=style)
            sid = f"{split}-{i:07d}"
            Image.fromarray(a).save(root / "img" / f"{sid}.png", compress_level=3)
            fo.write(json.dumps({"id": sid, "text": text, "font": fo_["file"]}) + "\n")
    print(split, n, "crops in", root, "fonts", len(pool))


# ---------------------------------------------------------------- train / eval
def load_split(d, split):
    from PIL import Image
    rows = [json.loads(l) for l in open(pathlib.Path(d) / split / "labels.jsonl", encoding="utf-8")]
    X = np.stack([np.round(prep(np.asarray(Image.open(pathlib.Path(d) / split / "img" / f"{r['id']}.png").convert("L"))) * 255).astype(np.uint8)
                  for r in rows])  # uint8 in memory (200k crops = 2 GB); /255 at use
    return rows, X


def greedy(logits):
    out = []
    for seq in logits.argmax(-1):
        s, prev = [], BLANK
        for c in seq:
            if c != prev and c != BLANK:
                s.append(VOC[c])
            prev = c
        out.append("".join(s))
    return out


def scores(rows, preds):
    """criteria of INDIC_CRNN_V2.md: separator confusion, 4-digit-year digit loss, exact per family."""
    sep_n = sep_bad = yr_n = yr_bad = yr_bad3 = yr_first = 0
    fam = {}
    for r, p in zip(rows, preds):
        t = r["text"]
        k = ("date" if "/" in t or (t.count("-") == 2) else "grouped" if "," in t else "decimal" if "." in t else "other")
        fam.setdefault(k, [0, 0]); fam[k][0] += 1; fam[k][1] += p == t
        if len(p) == len(t):
            for a, b in zip(t, p):
                if a in ",.":
                    sep_n += 1; sep_bad += b in ",." and b != a
        else:
            sep_n += sum(c in ",." for c in t); sep_bad += sum(c in ",." for c in t) if sorted(t.replace(",", ".")) == sorted(p.replace(",", ".")) else 0
        if k == "date":
            yrs = [x for x in t.replace("-", "/").split("/") if len(x) == 4]
            yr_n += len(yrs)
            pp = p.replace("-", "/").split("/")
            yr_bad += sum(1 for y in yrs if y not in pp and any(len(x) == 3 and y.endswith(x) or y.startswith(x) for x in pp))
            # V3 corrected rule (INDIC_CRNN_V3.md): the year is lost one digit iff it is absent and some read token is the
            # year with exactly one digit deleted (the old rule above also matches any prefix token, even an empty one)
            for y in yrs:
                if y not in pp:
                    dels = {y[:i] + y[i + 1:] for i in range(4)}
                    yr_bad3 += any(x in dels for x in pp); yr_first += y[1:] in pp
    return {"n": len(rows), "exact": round(sum(p == r["text"] for r, p in zip(rows, preds)) / max(1, len(rows)), 5),
            "sep_n": sep_n, "sep_swapped": sep_bad, "year_n": yr_n, "year_digit_lost": yr_bad,
            "year_digit_lost_v3": yr_bad3, "year_first_digit_dropped": yr_first,
            "families": {k: {"n": v[0], "exact": round(v[1] / v[0], 5)} for k, v in sorted(fam.items())}}


def run_onnx(path, X):
    import onnxruntime as ort
    s = ort.InferenceSession(path, providers=["CPUExecutionProvider"])
    return np.concatenate([s.run(None, {"x": X[k:k + 256]})[0] for k in range(0, len(X), 256)])


def train(a):
    import torch
    torch.manual_seed(a.seed); random.seed(a.seed); np.random.seed(a.seed)
    dev = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    rows, X = load_split(a.data, a.train_split)
    Y = [[VOC.index(c) for c in r["text"]] for r in rows]
    vrows, VX = load_split(a.data, a.sel) if (pathlib.Path(a.data) / a.sel).exists() else (None, None)
    net = build()
    if a.init:
        load_onnx_weights(net, a.init)
    net.to(dev)
    opt = torch.optim.AdamW(net.parameters(), lr=a.lr, weight_decay=1e-4)
    steps = a.epochs * math.ceil(len(rows) / a.bs)
    sched = torch.optim.lr_scheduler.OneCycleLR(opt, a.lr, total_steps=steps, pct_start=0.1)
    ctc = torch.nn.CTCLoss(blank=BLANK, zero_infinity=True)
    best, hist = -1.0, []
    for ep in range(a.epochs):
        net.train(); idx = np.random.permutation(len(rows)); t0 = time.time(); tot = 0.0
        for k in range(0, len(idx), a.bs):
            b = idx[k:k + a.bs]
            x = torch.from_numpy(X[b]).to(dev).float() / 255.0
            lp = net(x).log_softmax(-1).permute(1, 0, 2)
            tg = torch.tensor(sum((Y[i] for i in b), []))
            tl = torch.tensor([len(Y[i]) for i in b])
            loss = ctc(lp.cpu(), tg, torch.full((len(b),), lp.shape[0], dtype=torch.long), tl)
            opt.zero_grad(); loss.backward(); torch.nn.utils.clip_grad_norm_(net.parameters(), 5.0); opt.step(); sched.step()
            tot += loss.item()
        rec = {"epoch": ep + 1, "loss": round(tot / math.ceil(len(idx) / a.bs), 4), "s": round(time.time() - t0)}
        if VX is not None:  # epoch selection on indic_sel (train fonts, fresh seeds); indic_devf stays for the criteria
            net.eval()
            with torch.no_grad():
                lg = np.concatenate([net(torch.from_numpy(VX[k:k + 512]).to(dev).float() / 255.0).cpu().numpy() for k in range(0, len(VX), 512)])
            sc = scores(vrows, greedy(lg)); rec.update({"dev_exact": sc["exact"], "dev_sep_swapped": sc["sep_swapped"], "dev_year_lost": sc["year_digit_lost"]})
            if sc["exact"] > best:
                best = sc["exact"]; export(net, a.out); net.to(dev)
                print(json.dumps({"exported_epoch": ep + 1, **{k: sc[k] for k in ("exact", "sep_swapped", "year_digit_lost")}}), flush=True)
        print(json.dumps(rec), flush=True); hist.append(rec)
    if VX is None:
        export(net, a.out)
    json.dump({"history": hist, "best_dev_exact": best}, open(pathlib.Path(a.out).with_suffix(".train.json"), "w"), indent=1)


def main():
    ap = argparse.ArgumentParser(); sp = ap.add_subparsers(dest="cmd", required=True)
    p = sp.add_parser("parity"); p.add_argument("v1")
    p = sp.add_parser("data"); p.add_argument("out"); p.add_argument("split", choices=list(SEED_BASE)); p.add_argument("n", type=int); p.add_argument("--start", type=int, default=0)
    p = sp.add_parser("train"); p.add_argument("data"); p.add_argument("out"); p.add_argument("--init"); p.add_argument("--epochs", type=int, default=8)
    p.add_argument("--bs", type=int, default=128); p.add_argument("--lr", type=float, default=1e-3); p.add_argument("--seed", type=int, default=1)
    p.add_argument("--train-split", default="train"); p.add_argument("--sel", default="indic_sel", help="epoch-selection split (V3: indic_sel3)")
    p = sp.add_parser("eval"); p.add_argument("model"); p.add_argument("data"); p.add_argument("split"); p.add_argument("--out")
    a = ap.parse_args()
    if a.cmd == "parity":
        net = load_onnx_weights(build(), a.v1)
        d = parity(net, a.v1); print("rebuild vs v1 max|diff|", d); assert d < 1e-4
        import tempfile, os
        tmp = os.path.join(tempfile.mkdtemp(), "rt.onnx"); export(net, tmp)
        d2 = parity(net, tmp); print("re-export vs torch max|diff|", d2); assert d2 < 1e-4
    elif a.cmd == "data":
        make(a.out, a.split, a.n, a.start)
    elif a.cmd == "train":
        train(a)
    else:
        rows, X = load_split(a.data, a.split)
        X = X.astype(np.float32) / 255.0
        res = {"model": a.model, "split": a.split, **scores(rows, greedy(run_onnx(a.model, X)))}
        print(json.dumps(res, indent=1))
        if a.out:
            json.dump(res, open(a.out, "w"), indent=1)


if __name__ == "__main__":
    main()
