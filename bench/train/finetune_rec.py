"""Method 1: CPU fine-tune of a PP-OCR recogniser (default: PP-OCRv5 Arabic mobile) on synthetic
financial / letter / memo / invoice line crops (make_rec_data.py), Arabic and English mixed 50/50.

Recipe (CPU-feasible, ~minutes per epoch on 3 threads):
 * split the ONNX at the backbone output (p2o.pd_op.pool2d.2.0); the backbone stays FROZEN and runs
   in onnxruntime once per crop to cache features (fp16, in RAM);
 * the neck (SVTR) + CTC head (~0.33 M params) is converted ONNX -> PyTorch with onnx2torch (no
   Paddle, no pickle; parity checked to 1e-5) and fine-tuned with CTC loss on VISUAL-order targets
   (synth/order.py), AdamW + cosine, L2-SP pull toward the original weights (limits forgetting);
 * model selection on a held-out slice of TRAIN fonts (never calib/gate);
 * export head -> ONNX, merge with the frozen backbone, append Softmax, copy the 'character'
   metadata: same I/O as the original, drop-in for the app's model manifest.

usage: python bench/train/finetune_rec.py DATA_DIR OUT.onnx [--base BASE.onnx] [--epochs 8]
       [--lr 5e-4] [--l2sp 1e-3] [--threads 3] [--limit N]

GPU recipe (--full, backbone unfrozen), all optional:
 * --amp: float16 autocast + GradScaler for the network; the CTC loss and L2-SP stay float32.
 * --max-px P: batches by size, N x W <= P, with W rounded up to --width-step, so few batch shapes occur
   and memory stays flat. Use both on a small GPU. Measured on an RTX 2070: peak memory grows with
   N x W, and past 8 GB Windows pages GPU memory and a step takes 10x longer; with --amp the first
   step of every new shape takes about 6 s, so --amp needs --max-px when widths vary.
 * --gpus 0 (or 2): DistributedDataParallel, one process per GPU; --bs and --max-px are per GPU. Each
   process gets its own batches from a shared shuffled list and only gradients are averaged, so the
   batch width may differ between GPUs. Not nn.DataParallel: its replicas of this onnx2torch graph
   crash ("CUDA error: misaligned address" in a Reshape, even one replica at a time). NOT YET RUN:
   the only machine tried has one GPU, and its Windows torch has no working gloo device, so
   --ddp-same-gpu N (N processes on one GPU) fails there too. Try it on two GPUs for a few minutes
   before relying on it. The default stays one GPU.
 * --hours: learning rate follows the same one-cycle shape, on max(step progress, time progress), and
   training stops when it reaches 1, mid-epoch if need be. A time cut therefore always ends annealed.
 * --val-vocab DIR (or DATA_DIR/val_vocab, make_rec_data.py split val_vocab): checkpoint selection
   by held-out words and pseudo-words, per language, among checkpoints whose train-font slice is
   within --select-margin of the best. Never point this at gate_vocab: the gate's words must not
   choose the model.
 * OUT.ckpt.onnx holds the best checkpoint so far; OUT.epN.onnx is each epoch's model (for a devf
   sweep over epochs, rules v3 rule 8), in case the run dies.
 * --save-minutes M writes OUT.state.npz every M minutes (arrays and JSON, no pickle). --resume continues
   from it: same weights, Adam moments, EMA, scaler, position in the epoch and learning rate; a pause
   does not count against --hours. Creating the file OUT.pause makes the run save and exit with
   code 75 at the next step. One process only, with --hours.
"""
import argparse, json, math, os, pathlib, random, sys, time
import numpy as np

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
from synth.order import visual  # noqa: E402

CUT = "p2o.pd_op.pool2d.2.0"       # backbone output (N, 480, 1, T)
LOGITS = "p2o.pd_op.add.100.0"      # pre-softmax logits (N, T, C)
RANK = {"x": 4, CUT: 4, LOGITS: 3}


def extract(base, out, ins, outs):
    """onnx.utils.extract_model, minus value_info entries that shape inference left without a shape
    (the opset-17 rewrite of the official PaddleOCR export has some; the checker rejects them)."""
    import onnx, onnx.utils
    e = onnx.utils.Extractor(onnx.load(base))
    m = e.extract_model(ins, outs)
    keep = [v for v in m.graph.value_info if v.type.tensor_type.HasField("shape")]
    del m.graph.value_info[:]; m.graph.value_info.extend(keep)
    for v in list(m.graph.input) + list(m.graph.output):  # graph I/O must carry a shape: N,C,H,W / N,T,C
        t = v.type.tensor_type
        if not t.HasField("shape"):
            for k in range(RANK[v.name]):
                t.shape.dim.add().dim_param = f"{v.name}_d{k}"
    onnx.checker.check_model(m); onnx.save(m, out)


def split_model(base, work, write=True):
    import onnx
    m = onnx.load(base)
    inp = m.graph.input[0].name
    bb, hd = f"{work}/backbone.onnx", f"{work}/head_logits.onnx"
    if write:
        extract(base, bb, [inp], [CUT])
        extract(base, hd, [CUT], [LOGITS])
    chars = dict((p.key, p.value) for p in m.metadata_props)["character"]
    return bb, hd, inp, chars, m


def load_img(d, split, rid):
    from PIL import Image
    im = np.asarray(Image.open(f"{d}/{split}/img/{rid}.png").convert("RGB"))[:, :, ::-1]
    return (im.astype(np.float32).transpose(2, 0, 1) / 255.0 - 0.5) / 0.5


class Crops:
    """Batches of padded image tensors for --full, decoded in DataLoader worker processes."""
    def __init__(self, d, rows, split="train", step=1):
        self.d, self.ids, self.split, self.step = d, [r["id"] for r in rows], split, step

    def __call__(self, idx):
        ims = [load_img(self.d, self.split, self.ids[i]) for i in idx]
        W = max(320, max(im.shape[2] for im in ims))
        x = np.zeros((len(idx), 3, 48, math.ceil(W / self.step) * self.step), np.float32)
        for j, im in enumerate(ims):
            x[j, :, :, : im.shape[2]] = im
        return x


class Batches:
    """Module level, not a local class: Windows starts workers by spawn and must pickle this."""
    def __init__(self, fn, batches):
        self.fn, self.batches = fn, batches

    def __len__(self):
        return len(self.batches)

    def __getitem__(self, k):
        return self.fn(self.batches[k])


def thread_loader(fn, batches, workers):
    """Same as the DataLoader below, with threads (PNG decoding releases the GIL)."""
    import collections, torch
    from concurrent.futures import ThreadPoolExecutor
    ex = ThreadPoolExecutor(workers)
    try:
        todo, pending = iter(batches), collections.deque()
        for b in todo:
            pending.append(ex.submit(fn, b))
            if len(pending) >= 2 * workers:
                break
        while pending:
            yield torch.from_numpy(pending.popleft().result())
            for b in todo:
                pending.append(ex.submit(fn, b))
                break
    finally:
        ex.shutdown(wait=False, cancel_futures=True)


def loader(fn, batches, workers):
    """Iterate fn(b) for b in batches, in order, prefetched by worker processes. On Windows, by
    threads: every DataLoader there spawns its workers anew, each importing torch (measured: a
    2-minute run spent over 60 s on that and made 3 training steps)."""
    if os.name == "nt" and workers:
        return thread_loader(fn, batches, workers)
    import torch.utils.data as tud
    return tud.DataLoader(Batches(fn, batches), batch_size=None, shuffle=False, num_workers=workers, pin_memory=True,
                          persistent_workers=False, prefetch_factor=4 if workers else None)


def _count_widths(ids, Tlen, step):
    out = {}
    for i in ids:
        w = math.ceil(Tlen[i] * 8 / step) * step
        out[w] = out.get(w, 0) + 1
    return out


def one_cycle(lr, p, pct_start=0.1):
    """The shape of OneCycleLR(pct_start=0.1, anneal_strategy='cos') at progress p in [0, 1]."""
    p = min(1.0, max(0.0, p))
    if p < pct_start:
        return lr / 25 + (lr - lr / 25) * (1 - math.cos(math.pi * p / pct_start)) / 2
    q = (p - pct_start) / (1 - pct_start)
    return lr / 25e4 + (lr - lr / 25e4) * (1 + math.cos(math.pi * q)) / 2


def features(bb, inp, d, split, rows, threads):
    """Backbone features exactly as at inference: batches sorted by width, zero-padded to >= 320."""
    import onnxruntime as ort
    so = ort.SessionOptions(); so.intra_op_num_threads = threads
    s = ort.InferenceSession(bb, so, providers=["CPUExecutionProvider"])
    from PIL import Image
    widths = [Image.open(f"{d}/{split}/img/{r['id']}.png").size[0] for r in rows]
    order = sorted(range(len(rows)), key=lambda i: widths[i])
    feats = [None] * len(rows); t0 = time.time()
    for k in range(0, len(order), 32):
        idx = order[k:k + 32]
        ims = [load_img(d, split, rows[i]["id"]) for i in idx]
        W = max(320, max(im.shape[2] for im in ims))
        x = np.zeros((len(ims), 3, 48, W), np.float32)
        for j, im in enumerate(ims):
            x[j, :, :, : im.shape[2]] = im
        f = s.run(None, {inp: x})[0]  # N,480,1,T
        for j, i in enumerate(idx):
            T = max(40, math.ceil(widths[i] / 8))
            feats[i] = f[j, :, 0, :T].astype(np.float16)
        if k % 3200 == 0:
            print(f"  feats {split} {k}/{len(rows)} {time.time() - t0:.0f}s", flush=True)
    pad = s.run(None, {inp: np.zeros((1, 3, 48, 320), np.float32)})[0][0, :, 0, 20].astype(np.float16)
    return feats, pad


def make_trainable_and_map(net, head_model):
    """onnx2torch keeps MatMul/Add/Mul constants as buffers: promote float tensors (numel > 1) to
    Parameters, then map every Parameter to the ONNX initializer holding the same values."""
    import torch
    from onnx import numpy_helper
    mod = net.initializers
    for name, b in list(mod.named_buffers(recurse=False)):
        if b.is_floating_point() and b.numel() > 1:
            delattr(mod, name)
            mod.register_parameter(name, torch.nn.Parameter(b.detach().clone()))
    inits = [(i.name, numpy_helper.to_array(i)) for i in head_model.graph.initializer]
    used, pmap = set(), {}
    for pname, p in net.named_parameters():
        a = p.detach().numpy()
        hits = [n for n, v in inits if n not in used and v.shape == a.shape and v.dtype == a.dtype and np.array_equal(v, a)]
        if not hits:
            raise SystemExit(f"no ONNX initializer matches {pname} {a.shape}")
        used.add(hits[0]); pmap[pname] = hits[0]
    return pmap


def encode(rows, chars):
    idx = {c: i + 1 for i, c in enumerate(chars)}
    idx[" "] = len(chars) + 1
    out, miss = [], {}
    for r in rows:
        t = visual(r["text"])
        ids = [idx.get(c) for c in t]
        if None in ids:
            for c in t:
                if c not in idx:
                    miss[c] = miss.get(c, 0) + 1
            out.append(None)
        else:
            out.append(ids)
    return out, miss


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("data"); ap.add_argument("out")
    ap.add_argument("--base", default="/home/user/ic-models/arabic_PP-OCRv5_rec_mobile.onnx")
    ap.add_argument("--epochs", type=int, default=8); ap.add_argument("--lr", type=float, default=5e-4)
    ap.add_argument("--l2sp", type=float, default=1e-3); ap.add_argument("--threads", type=int, default=3)
    ap.add_argument("--bs", type=int, default=64); ap.add_argument("--limit", type=int, default=0)
    ap.add_argument("--val", type=int, default=1500); ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--full", action="store_true", help="unfreeze the backbone (GPU recommended)")
    ap.add_argument("--workers", type=int, default=0, help="--full: image-decoding worker processes")
    ap.add_argument("--hours", type=float, default=0, help="wall-clock budget: the learning rate anneals to its end value by then, and training stops there")
    ap.add_argument("--amp", action="store_true", help="float16 autocast + GradScaler (CTC stays float32)")
    ap.add_argument("--max-px", type=int, default=0, help="batch by size instead of --bs: crops x width <= this (per GPU)")
    ap.add_argument("--width-step", type=int, default=64, help="with --max-px: round batch widths up to a multiple of this")
    ap.add_argument("--gpus", type=int, default=1, help="GPUs to use, 0 = all present; --bs and --max-px are per GPU")
    ap.add_argument("--ddp-same-gpu", type=int, default=0, help="test only: this many processes on GPU 0")
    ap.add_argument("--eval-bs", type=int, default=128, help="validation batch size")
    ap.add_argument("--val-vocab", default="", help="folder with val_vocab/ (default DATA/val_vocab if present): select the checkpoint by held-out words")
    ap.add_argument("--select-margin", type=float, default=0.01, help="a checkpoint must be within this of the best train-font slice to be selected")
    ap.add_argument("--log-every", type=int, default=200, help="steps between speed and loss lines")
    ap.add_argument("--lp-epochs", type=int, default=0, help="LP-FT: first N epochs train only the neck + CTC head")
    ap.add_argument("--occ-weight", type=float, default=1.0, help="loss weight of crops with a stamp/signature over the text")
    ap.add_argument("--conf-penalty", type=float, default=0.0, help="beta: subtract beta * mean frame entropy (keeps probabilities honest)")
    ap.add_argument("--ema", type=float, default=0.0, help="exponential moving average of weights (e.g. 0.999); EMA weights are evaluated and exported")
    ap.add_argument("--save-minutes", type=float, default=0, help="write OUT.state.npz this often (needs --hours, one process)")
    ap.add_argument("--resume", action="store_true", help="continue from OUT.state.npz if it exists")
    a = ap.parse_args()
    import torch
    n = torch.cuda.device_count()
    world = a.ddp_same_gpu or ((min(n, a.gpus or n) or 1) if a.full else 1)
    work = pathlib.Path(a.out).with_suffix("").as_posix() + ".work"; pathlib.Path(work).mkdir(exist_ok=True)
    if world > 1:
        pathlib.Path(f"{work}/ddp.store").unlink(missing_ok=True)
        torch.multiprocessing.spawn(run, args=(a, world, work), nprocs=world, join=True)
    else:
        run(0, a, 1, work)


def run(rank, a, world, work):
    import builtins, datetime, torch, onnx
    from onnx2torch import convert
    print = builtins.print if rank == 0 else (lambda *x, **k: None)  # one process talks
    dist, backend = None, None
    if world > 1:
        import torch.distributed as dist
        backend = "nccl" if dist.is_nccl_available() and torch.cuda.is_available() else "gloo"
        if os.name == "nt":
            os.environ.setdefault("GLOO_DEVICE_TRANSPORT", "UV")
            os.environ.setdefault("USE_LIBUV", "1")
        dist.init_process_group(backend, init_method=f"file:///{work}/ddp.store", rank=rank, world_size=world,
                                timeout=datetime.timedelta(hours=6))  # waits while rank 0 validates
    sync = (lambda: dist.barrier()) if world > 1 else (lambda: None)
    torch.set_num_threads(a.threads); torch.manual_seed(a.seed); random.seed(a.seed)  # same seed: every process shuffles alike
    if rank:
        sync()  # rank 0 writes the split models first
    bb, hd, inp, chars_s, base_model = split_model(a.base, work, write=rank == 0)
    chars = chars_s.splitlines()
    rows = [json.loads(x) for x in open(f"{a.data}/train/labels.jsonl", encoding="utf-8")]
    if a.limit:
        rows = rows[: a.limit]
    targets, miss = encode(rows, chars)
    print("chars missing from the dictionary (samples skipped):", miss, flush=True)
    keep = [i for i, t in enumerate(targets) if t is not None]
    rows = [rows[i] for i in keep]; targets = [targets[i] for i in keep]
    t0 = time.time()
    dev = torch.device(("cuda:0" if a.ddp_same_gpu else f"cuda:{rank}") if torch.cuda.is_available() else "cpu")
    use_amp = a.amp and dev.type == "cuda"
    bs, eval_bs = a.bs, a.eval_bs
    # validation by held-out words: the word list is in no template and in no gate
    vroot = a.val_vocab or (a.data if pathlib.Path(f"{a.data}/val_vocab/labels.jsonl").exists() else "")
    vrows, vtargets = [], []
    if vroot:
        if not a.full:
            raise SystemExit("--val-vocab needs --full")
        vrows = [json.loads(x) for x in open(f"{vroot}/val_vocab/labels.jsonl", encoding="utf-8")]
        vtargets, vmiss = encode(vrows, chars)
        keep = [i for i, t in enumerate(vtargets) if t is not None]
        vrows = [vrows[i] for i in keep]; vtargets = [vtargets[i] for i in keep]
        vTlen = [max(40, math.ceil(r["w"] / 8)) for r in vrows]
        print(f"model selection: {len(vrows)} held-out word crops in {vroot}; chars missing: {vmiss}", flush=True)
    if a.full:  # end-to-end (backbone unfrozen): images in, meant for a GPU (Kaggle/Colab)
        from PIL import Image
        hd = f"{work}/full_logits.onnx"
        if rank == 0:
            extract(a.base, hd, [inp], [LOGITS])
            sync()
        from concurrent.futures import ThreadPoolExecutor  # many threads: slow network file systems (Kaggle input)
        size = lambda r: r["w"] if "w" in r else Image.open(f"{a.data}/train/img/{r['id']}.png").size[0]
        with ThreadPoolExecutor(64) as ex:
            widths = list(ex.map(size, rows, chunksize=256))
        Tlen = [max(40, math.ceil(w / 8)) for w in widths]
    else:
        if rank == 0:
            sync()
        feats, pad = features(bb, inp, a.data, "train", rows, a.threads)
        Tlen = [f.shape[1] for f in feats]
    print(f"inputs ready: {len(rows)} crops in {time.time() - t0:.0f}s (full={a.full}, device={dev})", flush=True)
    need = lambda t: len(t) + sum(1 for x, y in zip(t, t[1:]) if x == y)  # CTC: repeats need a blank
    ok = [i for i in range(len(rows)) if need(targets[i]) <= Tlen[i]]
    print(f"usable {len(ok)}/{len(rows)} (label fits CTC length)", flush=True)
    # model-selection slice: last docs of TRAIN fonts/seeds (never calib or gate)
    val, tr = ok[-a.val:], ok[: -a.val]

    net = convert(onnx.load(hd))
    pmap = make_trainable_and_map(net, onnx.load(hd))
    net.to(dev)
    print(f"trainable tensors {len(pmap)}, params {sum(p.numel() for p in net.parameters())}; processes {world} ({backend}), batch {f"N x W <= {a.max_px}" if a.max_px else bs} each, amp {use_amp}", flush=True)
    init = {k: v.detach().clone() for k, v in net.named_parameters()}  # L2-SP anchor
    head_inits = {i.name for i in onnx.load(f"{work}/head_logits.onnx").graph.initializer}
    backbone = [p for k, p in net.named_parameters() if pmap[k] not in head_inits]
    print(f"backbone tensors {len(backbone)}, head tensors {len(pmap) - len(backbone)}", flush=True)
    ema = {k: v.detach().clone() for k, v in net.named_parameters()} if a.ema else None

    class swap_ema:
        """evaluate / export with the EMA weights, then restore the live ones."""
        def __enter__(self):
            if ema:
                self.live = {k: p.detach().clone() for k, p in net.named_parameters()}
                with torch.no_grad():
                    for k, p in net.named_parameters():
                        p.copy_(ema[k])

        def __exit__(self, *e):
            if ema:
                with torch.no_grad():
                    for k, p in net.named_parameters():
                        p.copy_(self.live[k])
    fwd = net
    if world > 1:  # buffers are constants here and BatchNorm is frozen: nothing to broadcast
        fwd = torch.nn.parallel.DistributedDataParallel(net, device_ids=[dev.index], broadcast_buffers=False)
    for m in net.modules():
        if isinstance(m, torch.nn.modules.batchnorm._BatchNorm):
            m.eval()  # frozen BN statistics (small batches of cached features)
    opt = torch.optim.AdamW(net.parameters(), lr=a.lr, weight_decay=0.0)
    if a.max_px:
        per_epoch = sum(c // max(1, a.max_px // w) for w, c in _count_widths(tr, Tlen, a.width_step).items()) // world
    else:
        per_epoch = math.ceil(len(tr) / (bs * world))
    steps = a.epochs * max(1, per_epoch)
    sched = None if a.hours else torch.optim.lr_scheduler.OneCycleLR(opt, a.lr, total_steps=steps, pct_start=0.1, anneal_strategy="cos")
    ctc = torch.nn.CTCLoss(blank=0, zero_infinity=True, reduction="none")
    wts = torch.tensor([a.occ_weight if r.get("occluded") else 1.0 for r in rows])
    scaler = torch.amp.GradScaler(dev.type, enabled=use_amp)
    autocast = lambda on=True: torch.amp.autocast(dev.type, dtype=torch.float16, enabled=use_amp and on)

    def batch(ids):
        if a.full:
            ims = [load_img(a.data, "train", rows[i]["id"]) for i in ids]
            x = np.zeros((len(ids), 3, 48, max(320, max(im.shape[2] for im in ims))), np.float32)
            for j, im in enumerate(ims):
                x[j, :, :, : im.shape[2]] = im
            return torch.from_numpy(x).to(dev)
        T = max(Tlen[i] for i in ids)
        x = np.empty((len(ids), 480, 1, T), np.float32); x[:] = pad[None, :, None, None]
        for j, i in enumerate(ids):
            x[j, :, 0, : Tlen[i]] = feats[i]
        return torch.from_numpy(x).to(dev)

    step_w = a.width_step if a.max_px else 1
    crops = Crops(a.data, rows, step=step_w) if a.full else None
    vcrops = Crops(vroot, vrows, "val_vocab") if vroot else None

    def by_size():
        """Shuffled batches of one width each, all crops x width <= --max-px. Incomplete batches are
        left out (the shuffle covers them over the epochs): every batch shape then repeats."""
        buckets = {}
        for i in tr:
            buckets.setdefault(math.ceil(Tlen[i] * 8 / step_w) * step_w, []).append(i)
        out = []
        for w in sorted(buckets):
            ids = buckets[w]; random.shuffle(ids)
            n = max(1, a.max_px // w)
            out += [ids[k:k + n] for k in range(0, len(ids) - n + 1, n)]
        random.shuffle(out)
        return out

    def stream(bl, cr=None):
        if a.full:
            for b, x in zip(bl, loader(cr or crops, bl, a.workers)):
                yield b, x.to(dev, non_blocking=True)
        else:
            for b in bl:
                yield b, batch(b)

    def read_ok(ids, tgts, tl, cr=None):
        """-> {index: exact?} on a set of crops; network in eval mode, then back."""
        net.eval(); ok = {}
        with torch.no_grad():  # float32: without gradients it fits, and new shapes cost nothing extra
            srt = sorted(ids, key=lambda i: tl[i])
            for b, x in stream([srt[k:k + eval_bs] for k in range(0, len(srt), eval_bs)], cr):
                am = net(x).argmax(-1).cpu().numpy()
                for j, i in enumerate(b):
                    seq, prev = [], -1
                    for c in am[j]:
                        if c != prev and c != 0:
                            seq.append(int(c))
                        prev = c
                    ok[i] = seq == tgts[i]
        net.train()
        for m in net.modules():
            if isinstance(m, torch.nn.modules.batchnorm._BatchNorm):
                m.eval()
        return ok

    def evaluate(ids):
        ok = read_ok(ids, targets, Tlen)
        return sum(ok.values()) / max(1, len(ok))

    def evaluate_vocab():
        """Mean of the two languages' exact rate (equal weight), plus each slice for the log."""
        if not vroot:
            return None, {}
        ok = read_ok(range(len(vrows)), vtargets, vTlen, vcrops)
        out = {}
        for key, pred in (("ar", lambda r: r["lang"] == "ar"), ("en", lambda r: r["lang"] == "en"),
                          ("ar_pseudo", lambda r: r["lang"] == "ar" and r["kind"] == "pseudo_word"),
                          ("en_pseudo", lambda r: r["lang"] == "en" and r["kind"] == "pseudo_word")):
            hits = [ok[i] for i, r in enumerate(vrows) if pred(r)]
            out[key] = round(sum(hits) / max(1, len(hits)), 4)
        return (out["ar"] + out["en"]) / 2, out

    def write_onnx(state, path, info):
        """Trained tensors in a copy of the FULL base model (same graph, Softmax, metadata)."""
        from onnx import numpy_helper
        full = onnx.load(a.base)
        byname = {i.name: i for i in full.graph.initializer}
        for pname, iname in pmap.items():
            byname[iname].CopyFrom(numpy_helper.from_array(state[pname].detach().cpu().numpy().astype(np.float32), iname))
        keep = [m for m in full.metadata_props if m.key != "instaconvert_finetune"]  # base may be an earlier round
        del full.metadata_props[:]; full.metadata_props.extend(keep)
        full.metadata_props.append(onnx.StringStringEntryProto(key="instaconvert_finetune", value=json.dumps(
            {"base": pathlib.Path(a.base).name, "recipe": ("full" if a.full else "frozen backbone; neck+CTC head") + " fine-tuned (CTC, L2-SP) on synthetic crops",
             "epochs": a.epochs, "lr": a.lr, "l2sp": a.l2sp, "lp_epochs": a.lp_epochs, "ema": a.ema, "occ_weight": a.occ_weight,
             "conf_penalty": a.conf_penalty, "train_crops": len(tr), "val_exact_before": round(base_val, 4), **info})))
        onnx.checker.check_model(full)
        onnx.save(full, path + ".tmp"); pathlib.Path(path + ".tmp").replace(path)  # a kill never leaves half a model

    def pick(cands):
        """The checkpoint to keep. With held-out words: the best on them, among those within
        --select-margin of the best train-font slice, so a checkpoint that reads documents worse
        cannot win on pseudo-words alone. Without: the best train-font slice, as before."""
        if not cands:
            return None
        if vroot:
            top = max(c["val_exact"] for c in cands)
            return max((c for c in cands if c["val_exact"] >= top - a.select_margin), key=lambda c: (c["vocab"], c["val_exact"], c["step"]))
        return max(cands, key=lambda c: (c["val_exact"], -c["step"]))

    # ---- pause and resume: arrays and JSON in one .npz (no pickle), replaced atomically
    stem = str(pathlib.Path(a.out).with_suffix(""))
    state_file, pause_file = f"{stem}.state.npz", f"{a.out}.pause"
    if (a.save_minutes or a.resume) and (world > 1 or not a.hours):
        raise SystemExit("--save-minutes and --resume need --hours and one process")

    def save_state(ep, done, tot, nb, ep_rng):
        arr = {f"net/{k}": p.detach().cpu().numpy() for k, p in net.named_parameters()}
        if ema:
            arr.update({f"ema/{k}": v.cpu().numpy() for k, v in ema.items()})
        names = {id(p): k for k, p in net.named_parameters()}
        for p, st in opt.state.items():
            for key, v in st.items():
                arr[f"opt/{key}/{names[id(p)]}"] = torch.as_tensor(v).cpu().numpy()
        meta = {"ep": ep, "done": done, "tot": tot, "nb": nb, "step": step, "elapsed": time.time() - t_train, "budget": budget,
                "ep_rng": ep_rng, "scaler": scaler.state_dict(), "hist": hist, "cands": [{k: v for k, v in c.items() if k != "state"} for c in cands],
                "base_val": base_val, "base_vocab": base_vocab, "base_vocab_d": base_vocab_d, "sha_base": a.base, "max_px": a.max_px, "bs": a.bs, "seed": a.seed}
        arr["meta"] = np.array(json.dumps(meta))
        tmp = state_file + ".tmp.npz"
        np.savez(tmp, **arr)
        pathlib.Path(tmp).replace(state_file)

    def load_state():
        with np.load(state_file, allow_pickle=False) as z:
            meta = json.loads(str(z["meta"]))
            if (meta["max_px"], meta["bs"], meta["seed"]) != (a.max_px, a.bs, a.seed):
                raise SystemExit("this state file was made with another --max-px, --bs or --seed: batches would not line up")
            with torch.no_grad():
                for k, p in net.named_parameters():
                    p.copy_(torch.from_numpy(z[f"net/{k}"]).to(dev))
                    if ema:
                        ema[k].copy_(torch.from_numpy(z[f"ema/{k}"]).to(dev))
            for p_name, p in net.named_parameters():
                st = {}
                for key in ("step", "exp_avg", "exp_avg_sq"):
                    if f"opt/{key}/{p_name}" in z:
                        v = torch.from_numpy(z[f"opt/{key}/{p_name}"])
                        st[key] = v if key == "step" else v.to(dev)  # AdamW keeps its step count as a CPU scalar
                if st:
                    opt.state[p].update(st)
        scaler.load_state_dict(meta["scaler"])
        return meta

    def rng_get():
        v, st, g = random.getstate()
        return [v, list(st), g]

    def rng_set(x):
        random.setstate((x[0], tuple(x[1]), x[2]))

    resumed = load_state() if a.resume and os.path.exists(state_file) else None
    if resumed:
        base_val, base_vocab, base_vocab_d = resumed["base_val"], resumed["base_vocab"], resumed["base_vocab_d"]
        t_eval = 0.0
        print(f"resumed from {state_file}: epoch {resumed['ep'] + 1}, batch {resumed['done']}, step {resumed['step']}, {resumed['elapsed'] / 3600:.2f} h done", flush=True)
    else:
        t_eval = time.time()
        base_val, base_vocab, base_vocab_d = 0.0, None, {}
        if rank == 0:
            base_val = evaluate(val)
            base_vocab, base_vocab_d = evaluate_vocab()
        sync()
        t_eval = time.time() - t_eval
        print(f"validation takes {t_eval:.0f} s", flush=True)
        print(f"val exact (train-font slice) before: {base_val:.4f}; held-out words before: {base_vocab} {base_vocab_d}", flush=True)
    step, cands, hist, stop = 0, [], [], False
    t_train = time.time()
    # time left for training: what is left of the budget, minus one validation and the export
    budget = max(30.0, a.hours * 3600 - (t_train - t0) - t_eval - 60) if a.hours else 0
    if resumed:  # the clock continues where it stopped: a pause costs no training time
        step, hist, cands, budget = resumed["step"], resumed["hist"], resumed["cands"], resumed["budget"]
        t_train = time.time() - resumed["elapsed"]

    def progress():
        """Rank 0's clock decides for all, or the processes could stop at different steps."""
        p = torch.tensor([max(step / steps, (time.time() - t_train) / budget)], dtype=torch.float32, device=dev if backend == "nccl" else "cpu")
        if world > 1:
            dist.broadcast(p, 0)
        return float(p)

    def checkpoint(ep, tot, nb, t1):
        if rank:
            sync()
            return
        with swap_ema():
            v = evaluate(val)
            vo, vo_d = evaluate_vocab()
            state = {k: p.detach().cpu().clone() for k, p in net.named_parameters()}
        h = {"epoch": ep, "step": step, "loss": round(tot / max(1, nb), 4), "val_exact": round(v, 4), "s": round(time.time() - t1)}
        if vroot:
            h.update(vocab=round(vo, 4), vocab_detail=vo_d)
        hist.append(h)
        print(json.dumps(h), flush=True)
        write_onnx(state, f"{stem}.ep{ep}.onnx", {"checkpoint_epoch": ep})
        cands.append({**h, "model": f"{stem}.ep{ep}.onnx"})
        np.savez(f"{stem}.cand{ep}.npz", **{k: t.numpy() for k, t in state.items()})
        if v > base_val:
            b = pick([c for c in cands if c["val_exact"] > base_val])
            pathlib.Path(f"{stem}.ckpt.onnx").write_bytes(pathlib.Path(b["model"]).read_bytes())
        sync()

    def cand_state(c):
        with np.load(f"{stem}.cand{c['epoch']}.npz", allow_pickle=False) as z:
            return {k: torch.from_numpy(z[k]) for k in z.files}

    t_saved = time.time()
    if a.resume and resumed:
        rng_set(resumed["ep_rng"])
    for ep in range(resumed["ep"] if resumed else 0, a.epochs):
        ep_rng = rng_get()  # the shuffle of this epoch can be rebuilt from here
        if a.max_px:
            bl = by_size()
        else:  # length-bucketed shuffled batches
            srt = sorted(tr, key=lambda i: Tlen[i] + random.random() * 6)
            bl = [srt[k:k + bs] for k in range(0, len(srt), bs)]; random.shuffle(bl)
        if world > 1:  # the same number of batches each, or the last process waits for ever
            bl = bl[rank::world][:len(bl) // world]
        t1 = time.time(); tot = 0.0; nb = 0; done = 0
        if resumed and ep == resumed["ep"]:
            done, tot, nb = resumed["done"], resumed["tot"], resumed["nb"]
            bl = bl[done:]
        tw, seen, px, sctc, sreg = time.time(), 0, 0, 0.0, 0.0
        for b, x in stream(bl):
            if a.save_minutes and os.path.exists(pause_file):
                save_state(ep, done, tot, nb, ep_rng)
                print(f"paused: state saved at epoch {ep + 1}, batch {done}, step {step}; run again with --resume", flush=True)
                os._exit(75)  # at once: the loader threads hold nothing that needs a clean exit
            if a.save_minutes and time.time() - t_saved > a.save_minutes * 60:
                save_state(ep, done, tot, nb, ep_rng); t_saved = time.time()
            if a.hours:
                p = progress()
                if p >= 1:
                    stop = True
                    break
                for g in opt.param_groups:
                    g["lr"] = one_cycle(a.lr, p)
            with autocast():
                logits = fwd(x)
            with autocast(False):  # CTC and L2-SP in float32 whatever the network ran in
                lp = logits.float().log_softmax(-1).permute(1, 0, 2)  # T,N,C
                tg = torch.tensor(sum((targets[i] for i in b), []))
                tl = torch.tensor([len(targets[i]) for i in b]).to(dev)
                per = ctc(lp, tg.to(dev), torch.full((len(b),), lp.shape[0], dtype=torch.long).to(dev), tl)
                w_ = wts[b].to(dev)
                lctc = (per / tl.clamp(min=1) * w_).sum() / w_.sum()  # = CTCLoss 'mean' when all weights are 1
                lreg = a.l2sp * sum(((p_ - init[k]) ** 2).sum() for k, p_ in net.named_parameters()) if a.l2sp else torch.zeros(())
                loss = lctc + lreg
                if a.conf_penalty:
                    loss = loss - a.conf_penalty * (-(lp.exp() * lp).sum(-1)).mean()
            opt.zero_grad()
            scaler.scale(loss).backward()
            if ep < a.lp_epochs:  # LP phase: backbone frozen (its grads dropped, AdamW moments stay 0)
                for p_ in backbone:
                    p_.grad = None
            scaler.unscale_(opt)  # the clip below must see true gradients
            torch.nn.utils.clip_grad_norm_(net.parameters(), 5.0)
            scaler.step(opt); scaler.update()
            if sched:
                sched.step()
            if ema:
                with torch.no_grad():
                    for k, p_ in net.named_parameters():
                        ema[k].mul_(a.ema).add_(p_.detach(), alpha=1 - a.ema)
            step += 1; nb += 1; done += 1; tot += loss.item()
            seen += len(b); px += x.shape[0] * x.shape[3]; sctc += lctc.item(); sreg += lreg.item()
            if a.log_every and step % a.log_every == 0:
                dt = time.time() - tw
                print(json.dumps({"step": step, "crops_s": round(seen / dt, 1), "Mpx_s": round(px * 48 / dt / 1e6, 1), "lr": float(f"{opt.param_groups[0]['lr']:.3g}"),
                                  "ctc": round(sctc / a.log_every, 4), "l2sp_term": round(sreg / a.log_every, 5),
                                  "gpu_gb": round(torch.cuda.max_memory_allocated(dev) / 2**30, 2) if dev.type == "cuda" else 0}), flush=True)
                tw, seen, px, sctc, sreg = time.time(), 0, 0, 0.0, 0.0
        checkpoint(ep + 1, tot, nb, t1)
        if stop:
            print(f"time budget {a.hours} h reached in epoch {ep + 1}, step {step}, lr {opt.param_groups[0]['lr']:.3g}", flush=True)
            break
    if rank:
        dist.destroy_process_group()
        return
    good = [c for c in cands if c["val_exact"] > base_val]
    if not good:
        print("no improvement on the train-font slice; not exporting", flush=True)
        if world > 1:
            dist.destroy_process_group()
        return
    chosen = pick(good)
    best = chosen["val_exact"]
    print("selected checkpoint:", json.dumps(chosen), flush=True)
    state = cand_state(chosen)
    net.load_state_dict(state, strict=False); net.eval()
    write_onnx(state, a.out, {"val_exact_after": round(best, 4), "selected_epoch": chosen["epoch"], "vocab_before": base_vocab, "vocab_after": chosen.get("vocab")})
    # parity: exported ONNX == torch (backbone feats -> trained head -> softmax) at several widths
    import onnxruntime as ort
    s_full = ort.InferenceSession(a.out, providers=["CPUExecutionProvider"])
    s_bb = ort.InferenceSession(bb, providers=["CPUExecutionProvider"])
    worst = 0.0
    for w in (320, 560, 960):
        x = (np.random.default_rng(w).random((2, 3, 48, w), dtype=np.float32) * 2 - 1)
        y1 = s_full.run(None, {inp: x})[0]
        with torch.no_grad():
            xin = x if a.full else s_bb.run(None, {inp: x})[0]
            y2 = torch.softmax(net(torch.from_numpy(xin).to(dev)), -1).cpu().numpy()
        worst = max(worst, float(np.abs(y1 - y2).max()))
    print("exported", a.out, "parity max|diff|", worst, flush=True)
    assert worst < 1e-3, "export parity failed"
    json.dump({"history": hist, "val_before": base_val, "val_best": best, "train_crops": len(tr), "selected_epoch": chosen["epoch"],
               "vocab_before": base_vocab_d, "vocab_selected": chosen.get("vocab_detail"), "processes": world, "amp": use_amp, "bs": bs,
               "missing_chars": miss}, open(pathlib.Path(a.out).with_suffix(".train.json"), "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    if world > 1:
        dist.destroy_process_group()


if __name__ == "__main__":
    main()
