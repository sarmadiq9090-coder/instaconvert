"""Run the Kaggle notebook's recipe (kaggle/rec_full_finetune.ipynb) on a local GPU, e.g. the owner's RTX 2070.

Same RUN dict, same finetune_rec.py flags (full fine-tune, --threads 4, --val 3000, pin_memory off, CTC on the
CPU via ctc_cpu_over=0, optional sel/amp/logits). Differences, all recorded in run_<name>.json:
- the train folder is assembled with hard links (Windows has no unprivileged symlinks), labels in RUN['data']
  order, exactly as the notebook concatenates them;
- `hours` may be overridden with --hours (a safety cap only; the T4 runs never reached it);
- the hardware string and the wall time are recorded.

usage: python bench/train/local_run.py RUN.json DATASETS_DIR WORK_DIR [--hours H]
  RUN.json      the RUN dict as JSON (name, data, base, epochs, lr, l2sp, ema, bs, hours, workers, seed, ...)
  DATASETS_DIR  folder with one sub-folder per Kaggle dataset as downloaded (e.g. rec-armc/, base-r6raw/)
  WORK_DIR      output: <WORK_DIR>/<name>/{data/train, ar5_<name>.onnx, train_<name>.log, run_<name>.json}
"""
import argparse, glob, hashlib, json, os, pathlib, platform, subprocess, sys, time

HERE = pathlib.Path(__file__).parent


def find(root, pattern):
    return sorted(glob.glob(os.path.join(root, "**", pattern), recursive=True))


def tree(root, name):
    """folder holding train/labels.jsonl for dataset NAME (exact folder name first: rec-real3, not rec-real3ar)."""
    hits = [os.path.dirname(os.path.dirname(p)) for p in find(root, "train/labels.jsonl")]
    exact = [h for h in hits if os.path.basename(h) == name]
    loose = [h for h in hits if name in h.replace("\\", "/").split("/")]
    assert exact or loose, f"dataset {name} not found under {root}"
    return (exact or loose)[0]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("run"); ap.add_argument("datasets"); ap.add_argument("work")
    ap.add_argument("--hours", type=float, default=None, help="override RUN['hours'] (safety cap)")
    ap.add_argument("--micro", type=int, default=1, help="finetune_rec --micro: same batch update in N slices (8 GB GPUs)")
    a = ap.parse_args()
    RUN = json.load(open(a.run, encoding="utf-8"))
    out = pathlib.Path(a.work) / RUN["name"]; D = out / "data"
    (D / "train" / "img").mkdir(parents=True, exist_ok=True)
    for p in find(a.datasets, "SHA256SUMS*"):  # the files uploaded as-is, as the notebook checks them
        for line in open(p):
            sha, fn = line.split()
            f = os.path.join(os.path.dirname(p), fn)
            if os.path.isfile(f):
                assert hashlib.sha256(open(f, "rb").read()).hexdigest() == sha, fn
    base = find(a.datasets, RUN.get("base", "arabic_PP-OCRv5_rec_mobile.onnx"))[0]
    n = 0
    with open(D / "train" / "labels.jsonl", "w", encoding="utf-8", newline="\n") as fo:
        for item in RUN["data"]:
            name, cap = (item, None) if isinstance(item, str) else item
            root = tree(a.datasets, name)
            for k, line in enumerate(open(f"{root}/train/labels.jsonl", encoding="utf-8")):
                if cap is not None and k >= cap:
                    break
                fo.write(line); n += 1
                rid = json.loads(line)["id"]
                dst = D / "train" / "img" / f"{rid}.png"
                if not dst.exists():
                    os.link(f"{root}/train/img/{rid}.png", dst)
    sel = None
    if RUN.get("sel"):
        root = tree(a.datasets, RUN["sel"]); sel = str(out / "sel.jsonl")
        with open(sel, "w", encoding="utf-8", newline="\n") as fo:
            for line in open(f"{root}/train/labels.jsonl", encoding="utf-8"):
                rid = json.loads(line)["id"]; assert not rid.startswith(("calib", "gate")), rid
                fo.write(line)
                dst = D / "train" / "img" / f"{rid}.png"
                if not dst.exists():
                    os.link(f"{root}/train/img/{rid}.png", dst)
    print(RUN, n, "crops", "sel", sel, flush=True)
    import torch
    hw = torch.cuda.get_device_name(0) if torch.cuda.is_available() else "cpu"
    subprocess.run([sys.executable, str(HERE / "test_validate.py")], check=True, cwd=HERE.parent.parent)
    OUT = str(out / f"ar5_{RUN['name']}.onnx")
    hours = a.hours if a.hours is not None else RUN["hours"]
    cmd = [sys.executable, "-u", str(HERE / "finetune_rec.py"), str(D), OUT, "--base", base, "--full",
           "--epochs", str(RUN["epochs"]), "--lr", str(RUN["lr"]), "--l2sp", str(RUN["l2sp"]), "--bs", str(RUN["bs"]),
           "--workers", str(RUN.get("workers", 8)), "--threads", "4", "--val", "3000", "--hours", str(hours),
           "--lp-epochs", str(RUN.get("lp_epochs", 0)), "--ema", str(RUN.get("ema", 0)),
           "--occ-weight", str(RUN.get("occ_weight", 1.0)), "--conf-penalty", str(RUN.get("conf_penalty", 0)),
           "--seed", str(RUN.get("seed", 0)), "--ctc-cpu-over", str(RUN.get("ctc_cpu_over", 0))] \
        + (["--logits", RUN["logits"]] if RUN.get("logits") else []) + (["--sel", sel] if sel else []) \
        + (["--amp"] if RUN.get("amp") else []) + (["--micro", str(a.micro)] if a.micro > 1 else [])
    t0 = time.time()
    with open(out / f"train_{RUN['name']}.log", "w", encoding="utf-8") as log:
        p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8",
                             cwd=HERE.parent.parent)
        for line in p.stdout:
            if "W:onnxruntime" not in line:
                print(line, end=""); log.write(line); log.flush()
        rc = p.wait()
    rec = {**RUN, "hours": hours, "micro": a.micro, "gpu_hours": round((time.time() - t0) / 3600, 3), "hardware": f"{hw} local",
           "host": platform.platform(), "torch": torch.__version__, "exit_code": rc,
           "note": "local run: may differ from a T4 run only through GPU nondeterminism"}
    if os.path.exists(OUT):
        rec["sha256"] = hashlib.sha256(open(OUT, "rb").read()).hexdigest()
    json.dump(rec, open(out / f"run_{RUN['name']}.json", "w"), indent=1)
    print(json.dumps(rec), flush=True)
    sys.exit(rc)


if __name__ == "__main__":
    main()
