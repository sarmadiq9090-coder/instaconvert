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
"""
import argparse, json, math, os, pathlib, random, sys, time
import numpy as np

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
from synth.order import visual  # noqa: E402

PROGRESS = int(os.environ.get("IC_PROGRESS_EVERY", "0") or 0)
CUT = "p2o.pd_op.pool2d.2.0"       # backbone output (N, 480, 1, T)
LOGITS = "p2o.pd_op.add.100.0"      # pre-softmax logits (N, T, C)
RANK = {"x": 4, CUT: 4, LOGITS: 3}


def extract(base, out, ins, outs):
    """onnx.utils.extract_model, minus value_info entries that shape inference left without a shape
    (the opset-17 rewrite of the official PaddleOCR export has some; the checker rejects them)."""
    import onnx, onnx.utils
    src = onnx.load(base)
    known = {v.name for v in list(src.graph.value_info) + list(src.graph.input) + list(src.graph.output)}
    for name in list(ins) + list(outs):  # tensors shape inference left out (PP-OCRv3 Arabic logits)
        if name not in known:
            src.graph.output.append(onnx.helper.make_tensor_value_info(name, onnx.TensorProto.FLOAT, [f"{name}_d{k}" for k in range(RANK.get(name, 4))]))
    e = onnx.utils.Extractor(src)
    m = e.extract_model(ins, outs)
    keep = [v for v in m.graph.value_info if v.type.tensor_type.HasField("shape")]
    del m.graph.value_info[:]; m.graph.value_info.extend(keep)
    for v in list(m.graph.input) + list(m.graph.output):  # graph I/O must carry a shape: N,C,H,W / N,T,C
        t = v.type.tensor_type
        if not t.HasField("shape"):
            for k in range(RANK[v.name]):
                t.shape.dim.add().dim_param = f"{v.name}_d{k}"
    onnx.checker.check_model(m); onnx.save(m, out)


def split_model(base, work):
    import onnx
    m = onnx.load(base)
    inp = m.graph.input[0].name
    bb, hd = f"{work}/backbone.onnx", f"{work}/head_logits.onnx"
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
    def __init__(self, d, rows):
        self.d, self.ids = d, [r["id"] for r in rows]

    def __call__(self, idx):
        ims = [_load_id(self.d, self.ids[i]) for i in idx]
        x = np.zeros((len(idx), 3, 48, max(320, max(im.shape[2] for im in ims))), np.float32)
        for j, im in enumerate(ims):
            x[j, :, :, : im.shape[2]] = im
        return x


def _load_id(d, rid):
    return load_img(d, "train", rid)


class _Batches:
    """Map-style dataset fn(batches[k]); module level so that Windows (spawn) workers can pickle it."""
    def __init__(self, fn, batches): self.fn, self.batches = fn, batches
    def __len__(self): return len(self.batches)
    def __getitem__(self, k): return self.fn(self.batches[k])


def loader(fn, batches, workers):
    """Iterate fn(b) for b in batches, in order, prefetched by worker processes."""
    import torch.utils.data as tud
    return tud.DataLoader(_Batches(fn, batches), batch_size=None, shuffle=False, num_workers=workers, pin_memory=False,  # r8: CUDA illegal address raised from the pin-memory thread
                          persistent_workers=False, prefetch_factor=4 if workers else None)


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
    global LOGITS
    ap = argparse.ArgumentParser()
    ap.add_argument("data"); ap.add_argument("out")
    ap.add_argument("--base", default="/home/user/ic-models/arabic_PP-OCRv5_rec_mobile.onnx")
    ap.add_argument("--epochs", type=int, default=8); ap.add_argument("--lr", type=float, default=5e-4)
    ap.add_argument("--l2sp", type=float, default=1e-3); ap.add_argument("--threads", type=int, default=3)
    ap.add_argument("--bs", type=int, default=64); ap.add_argument("--limit", type=int, default=0)
    ap.add_argument("--val", type=int, default=1500); ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--full", action="store_true", help="unfreeze the backbone (GPU recommended)")
    ap.add_argument("--workers", type=int, default=0, help="--full: image-decoding worker processes")
    ap.add_argument("--logits", default=None, help="pre-softmax logits tensor (PP-OCRv3 Arabic: _v_687)")
    ap.add_argument("--hours", type=float, default=0, help="stop after the epoch that passes this wall-clock budget")
    ap.add_argument("--lp-epochs", type=int, default=0, help="LP-FT: first N epochs train only the neck + CTC head")
    ap.add_argument("--ctc-cpu-over", type=int, default=120, help="frames above which the CTC loss runs on the CPU")
    ap.add_argument("--occ-weight", type=float, default=1.0, help="loss weight of crops with a stamp/signature over the text")
    ap.add_argument("--conf-penalty", type=float, default=0.0, help="beta: subtract beta * mean frame entropy (keeps probabilities honest)")
    ap.add_argument("--ema", type=float, default=0.0, help="exponential moving average of weights (e.g. 0.999); EMA weights are evaluated and exported")
    ap.add_argument("--micro", type=int, default=1, help="split each batch into N slices of the same padded tensor and accumulate gradients (same update; less GPU memory)")
    ap.add_argument("--amp", action="store_true", help="CUDA fp16 autocast for the forward pass (log-softmax and CTC stay fp32), with GradScaler")
    ap.add_argument("--sel", default=None, help="labels.jsonl of a DEV selection set (e.g. a devf subset) used for epoch selection "
                    "instead of the train-font slice; its images must be in DATA/train/img under their ids (never trained on)")
    a = ap.parse_args()
    if a.logits:  # default: PP-OCRv5 Arabic (p2o.pd_op.add.100.0)
        RANK[a.logits] = 3; LOGITS = a.logits
    import torch, onnx
    from onnx2torch import convert
    torch.set_num_threads(a.threads); torch.manual_seed(a.seed); random.seed(a.seed)
    work = pathlib.Path(a.out).with_suffix("").as_posix() + ".work"; pathlib.Path(work).mkdir(exist_ok=True)
    bb, hd, inp, chars_s, base_model = split_model(a.base, work)
    chars = chars_s.splitlines()
    rows = [json.loads(x) for x in open(f"{a.data}/train/labels.jsonl", encoding="utf-8")]
    if a.limit:
        rows = rows[: a.limit]
    n_train = len(rows)
    if a.sel:  # STANDARD.md: early stopping on devf (dev data only; never calib or gate)
        sel_rows = [json.loads(x) for x in open(a.sel, encoding="utf-8")]
        assert not any(r["id"].startswith(("calib", "gate")) for r in sel_rows), "selection set must be dev data"
        rows = rows + sel_rows
    targets, miss = encode(rows, chars)
    print("chars missing from the dictionary (samples skipped):", miss, flush=True)
    keep = [i for i, t in enumerate(targets) if t is not None]
    is_sel = [i >= n_train for i in keep]
    rows = [rows[i] for i in keep]; targets = [targets[i] for i in keep]
    t0 = time.time()
    dev = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    if dev.type == "cuda" and os.environ.get("IC_CUDA_MEM_FRACTION"):  # local 8 GB GPUs (Windows): stay inside VRAM,
        torch.cuda.set_per_process_memory_fraction(float(os.environ["IC_CUDA_MEM_FRACTION"]))  # never sysmem fallback
    if a.full:  # end-to-end (backbone unfrozen): images in, meant for a GPU (Kaggle/Colab)
        from PIL import Image
        hd = f"{work}/full_logits.onnx"; extract(a.base, hd, [inp], [LOGITS])
        from concurrent.futures import ThreadPoolExecutor  # many threads: slow network file systems (Kaggle input)
        size = lambda r: r["w"] if "w" in r else Image.open(f"{a.data}/train/img/{r['id']}.png").size[0]
        with ThreadPoolExecutor(64) as ex:
            widths = list(ex.map(size, rows, chunksize=256))
        Tlen = [max(40, math.ceil(w / 8)) for w in widths]
    else:
        feats, pad = features(bb, inp, a.data, "train", rows, a.threads)
        Tlen = [f.shape[1] for f in feats]
    print(f"inputs ready: {len(rows)} crops in {time.time() - t0:.0f}s (full={a.full}, device={dev})", flush=True)
    need = lambda t: len(t) + sum(1 for x, y in zip(t, t[1:]) if x == y)  # CTC: repeats need a blank
    ok = [i for i in range(len(rows)) if need(targets[i]) <= Tlen[i]]
    print(f"usable {len(ok)}/{len(rows)} (label fits CTC length)", flush=True)
    # model-selection slice: last docs of TRAIN fonts/seeds (never calib or gate)
    if a.sel:
        val, tr = [i for i in ok if is_sel[i]], [i for i in ok if not is_sel[i]]
        print(f"epoch selection on {len(val)} dev crops ({a.sel})", flush=True)
    else:
        val, tr = ok[-a.val:], ok[: -a.val]

    net = convert(onnx.load(hd))
    pmap = make_trainable_and_map(net, onnx.load(hd))
    net.to(dev)
    print(f"trainable tensors {len(pmap)}, params {sum(p.numel() for p in net.parameters())}", flush=True)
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
    for m in net.modules():
        if isinstance(m, torch.nn.modules.batchnorm._BatchNorm):
            m.eval()  # frozen BN statistics (small batches of cached features)
    opt = torch.optim.AdamW(net.parameters(), lr=a.lr, weight_decay=0.0)
    steps = a.epochs * math.ceil(len(tr) / a.bs)
    sched = torch.optim.lr_scheduler.OneCycleLR(opt, a.lr, total_steps=steps, pct_start=0.1, anneal_strategy="cos")
    ctc = torch.nn.CTCLoss(blank=0, zero_infinity=True, reduction="none")
    use_amp = bool(a.amp and dev.type == "cuda")
    scaler = torch.amp.GradScaler("cuda", enabled=use_amp)
    wts = torch.tensor([a.occ_weight if r.get("occluded") else 1.0 for r in rows])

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

    crops = Crops(a.data, rows) if a.full else None

    def stream(bl):
        if a.full:
            for b, x in zip(bl, loader(crops, bl, a.workers)):
                yield b, x.to(dev)
        else:
            for b in bl:
                yield b, batch(b)

    def evaluate(ids):
        net.eval(); good = 0; ed = 0; n = 0
        with torch.no_grad():
            srt = sorted(ids, key=lambda i: Tlen[i])
            for b, x in stream([srt[k:k + 128] for k in range(0, len(srt), 128)]):
                am = net(x).argmax(-1).cpu().numpy()
                for j, i in enumerate(b):
                    seq, prev = [], -1
                    for c in am[j]:
                        if c != prev and c != 0:
                            seq.append(int(c))
                        prev = c
                    good += seq == targets[i]; n += 1
        net.train()
        for m in net.modules():
            if isinstance(m, torch.nn.modules.batchnorm._BatchNorm):
                m.eval()
        return good / max(1, n)

    best_epoch = [0]

    def export(state, epoch):
        """write the trained tensors into a copy of the FULL base model (same graph, Softmax, metadata)."""
        from onnx import numpy_helper
        full = onnx.load(a.base)
        byname = {i.name: i for i in full.graph.initializer}
        for pname, iname in pmap.items():
            byname[iname].CopyFrom(numpy_helper.from_array(state[pname].detach().cpu().numpy().astype(np.float32), iname))
        keep = [m for m in full.metadata_props if m.key != "instaconvert_finetune"]  # base may be an earlier round
        del full.metadata_props[:]; full.metadata_props.extend(keep)
        full.metadata_props.append(onnx.StringStringEntryProto(key="instaconvert_finetune", value=json.dumps(
            {"base": pathlib.Path(a.base).name, "recipe": ("full" if a.full else "frozen backbone; neck+CTC head") + " fine-tuned (CTC, L2-SP) on synthetic crops",
             "epochs": a.epochs, "best_epoch": epoch, "lr": a.lr, "l2sp": a.l2sp, "lp_epochs": a.lp_epochs, "ema": a.ema,
             "train_crops": len(tr), "val_exact_before": round(base_val, 4), "val_exact_after": round(best, 4)})))
        onnx.checker.check_model(full)
        onnx.save(full, a.out + ".tmp"); pathlib.Path(a.out + ".tmp").replace(a.out)
        best_epoch[0] = epoch

    base_val = evaluate(val)
    print(f"val exact ({'dev selection set' if a.sel else 'train-font slice'}) before: {base_val:.4f}", flush=True)
    best, best_state, step = base_val, None, 0
    hist = []
    for ep in range(a.epochs):
        # length-bucketed shuffled batches
        srt = sorted(tr, key=lambda i: Tlen[i] + random.random() * 6)
        bl = [srt[k:k + a.bs] for k in range(0, len(srt), a.bs)]; random.shuffle(bl)
        t1 = time.time(); tot = 0.0
        for b, x in stream(bl):
            # --micro N: the same batch in N slices of the SAME padded tensor (identical per-crop inputs), gradients
            # accumulated, one optimiser step: the batch-32 update of the recipe on a GPU with less memory.
            parts = [list(range(len(b)))] if a.micro <= 1 else [list(q) for q in np.array_split(np.arange(len(b)), a.micro)]
            wsum = wts[b].sum()
            opt.zero_grad(); loss_tot = 0.0
            for k_, part in enumerate(parts):
                bp = [b[j] for j in part]
                xp = x if len(parts) == 1 else x[torch.as_tensor(part, device=x.device)]
                with torch.autocast("cuda", dtype=torch.float16, enabled=use_amp):
                    logits = net(xp)
                lp = logits.float().log_softmax(-1).permute(1, 0, 2)  # T,N,C (fp32 for CTC)
                tg = torch.tensor(sum((targets[i] for i in bp), []))
                tl = torch.tensor([len(targets[i]) for i in bp])
                # long sequences (crops up to 1600 px): CUDA ctc_loss hit an illegal memory access in r8,
                # so wide batches compute the loss on the CPU (gradients flow back to the GPU)
                on_cpu = dev.type == "cpu" or lp.shape[0] > a.ctc_cpu_over
                ldev = torch.device("cpu") if on_cpu else dev
                per = ctc(lp.float().cpu() if on_cpu else lp, tg.to(ldev),
                          torch.full((len(bp),), lp.shape[0], dtype=torch.long).to(ldev), tl.to(ldev))
                w = wts[bp].to(per.device)
                per = per.to(dev) if not on_cpu else per
                loss = ((per / tl.to(per.device).clamp(min=1) * w).sum() / wsum.to(per.device)).to(dev)  # = CTCLoss 'mean' when all weights are 1
                if a.conf_penalty:
                    loss = loss - a.conf_penalty * (-(lp.exp() * lp).sum(-1)).mean() * (len(bp) / len(b))
                if a.l2sp and k_ == 0:
                    loss = loss + a.l2sp * sum(((p - init[k]) ** 2).sum() for k, p in net.named_parameters())
                scaler.scale(loss).backward(); loss_tot += loss.item()
            if ep < a.lp_epochs:  # LP phase: backbone frozen (its grads dropped, AdamW moments stay 0)
                for p in backbone:
                    p.grad = None
            scaler.unscale_(opt)
            torch.nn.utils.clip_grad_norm_(net.parameters(), 5.0)
            scaler.step(opt); scaler.update(); sched.step(); step += 1; tot += loss_tot
            if PROGRESS and step % PROGRESS == 0:  # optional in-epoch progress (local runs; env IC_PROGRESS_EVERY)
                print(f"  step {step} ep {ep + 1} loss {tot / max(1, step - ep * len(bl)):.4f} {time.time() - t1:.0f}s", flush=True)
            if ema:
                with torch.no_grad():
                    for k, p in net.named_parameters():
                        ema[k].mul_(a.ema).add_(p.detach(), alpha=1 - a.ema)
        with swap_ema():
            v = evaluate(val)
        hist.append({"epoch": ep + 1, "loss": round(tot / len(bl), 4), "val_exact": round(v, 4), "s": round(time.time() - t1)})
        print(json.dumps(hist[-1]), flush=True)
        if v > best:
            with swap_ema():
                best = v; best_state = {k: t.detach().clone() for k, t in net.state_dict().items()}
            export(best_state, ep + 1)  # keep the best model on disk: a later crash or time-out loses nothing
        if a.hours and time.time() - t0 > a.hours * 3600:
            print(f"time budget {a.hours} h reached after epoch {ep + 1}", flush=True)
            break
    if best_state is None:
        print("no improvement on the model-selection set; not exporting", flush=True)
        return
    net.load_state_dict(best_state); net.eval()

    print("exported", a.out, "from epoch", best_epoch[0], flush=True)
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
    json.dump({"history": hist, "val_before": base_val, "val_best": best, "train_crops": len(tr),
               "missing_chars": miss}, open(pathlib.Path(a.out).with_suffix(".train.json"), "w"), ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
