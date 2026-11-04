"""Rolling batches under a disk cap: build batch-NNN while the trainer consumes earlier ones.

usage: nohup python -I bench/data/rolling.py --data /home/user/ic-data \
          --sources bench/data/sources/real-pdfs.json --start 2 > /home/user/ic-data/rolling.log 2>&1 &
stop:  touch /home/user/ic-data/STOP   (or pkill -f bench/data/rolling.py)

Protocol with the training agent:
  * a batch is READY when OUT/READY exists (written last, after manifest-summary.json);
  * the trainer writes OUT/CONSUMED when it has copied/used the batch;
  * rolling.py then prunes it: deletes train page images and train line crops, keeps
    manifest.jsonl, manifest-summary.json, labels/ and the gate images (held-out eval sample).
  * at most --max-pending READY-but-not-CONSUMED batches exist at a time; nothing is built while
    /home/user/ic-data is above --cap-gb or the shared disk has less than --min-free-gb free.
Each batch takes the next chunk of real PDFs (re-fetched, sha256-checked, deleted after use) and a
new synthetic seed range; synthetic gate items always use the gate fonts and gate corpus articles.
"""
import argparse, json, pathlib, shutil, subprocess, sys, time

HERE = pathlib.Path(__file__).resolve().parent


def du(p):
    return sum(f.stat().st_size for f in pathlib.Path(p).rglob("*") if f.is_file()) / 1e9


def prune(b):
    for sub in ("pages/train", "lines/train"):
        shutil.rmtree(b / sub, ignore_errors=True)
    (b / "PRUNED").write_text(time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()))
    print("pruned", b.name, flush=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--data", required=True); ap.add_argument("--sources", required=True)
    ap.add_argument("--start", type=int, default=2); ap.add_argument("--max-batches", type=int, default=1000)
    ap.add_argument("--max-pending", type=int, default=2); ap.add_argument("--cap-gb", type=float, default=1.0)
    ap.add_argument("--min-free-gb", type=float, default=3.0); ap.add_argument("--synthetic", type=int, default=300)
    ap.add_argument("--real-docs", type=int, default=25); ap.add_argument("--real-pages", type=int, default=3)
    ap.add_argument("--workers", type=int, default=3); ap.add_argument("--base-seed", type=int, default=20261104)
    a = ap.parse_args()
    data = pathlib.Path(a.data)
    srcs = json.load(open(a.sources, encoding="utf-8"))
    # spread each language evenly over the list so every chunk has Arabic and English documents
    keyed = []
    by_lang = {}
    for x in srcs:
        by_lang.setdefault(x["lang"], []).append(x)
    for lang, xs in by_lang.items():
        keyed += [((i + 0.5) / len(xs), lang, x["id"], x) for i, x in enumerate(xs)]
    srcs = [k[3] for k in sorted(keyed, key=lambda k: k[:3])]
    n = a.start
    while n < a.start + a.max_batches:
        if (data / "STOP").exists():
            print("STOP file found", flush=True); return
        batches = sorted(data.glob("batch-*"))
        for b in batches:
            if (b / "CONSUMED").exists() and not (b / "PRUNED").exists():
                prune(b)
        pending = [b for b in batches if (b / "READY").exists() and not (b / "CONSUMED").exists()]
        free = shutil.disk_usage(data).free / 1e9
        need = 0.35 * a.synthetic / 300 + 0.15            # rough size of one batch, GB
        if len(pending) >= a.max_pending or du(data) + need > a.cap_gb or free < a.min_free_gb + need:
            time.sleep(120); continue
        out = data / f"batch-{n:03d}"
        if out.exists():
            n += 1; continue
        k = (n - a.start) * a.real_docs % max(1, len(srcs))
        chunk = (srcs + srcs)[k:k + a.real_docs]
        sub = data / "raw" / f"sources-batch-{n:03d}.json"
        sub.write_text(json.dumps(chunk, ensure_ascii=False))
        subprocess.run([sys.executable, "-I", str(HERE / "fetch.py"), str(sub), str(data / "raw"), "--max-mb", "100000"], check=False)
        r = subprocess.run([sys.executable, "-I", str(HERE / "build_batch.py"), "--out", str(out),
                            "--fonts", str(data / "fonts"), "--corpus", str(data / "corpus"), "--names", str(data / "raw" / "wikidata"),
                            "--sources", str(sub), "--raw", str(data / "raw"), "--synthetic", str(a.synthetic),
                            "--real-pages", str(a.real_pages), "--workers", str(a.workers), "--seed", str(a.base_seed + n),
                            "--delete-raw", "--min-free-gb", str(a.min_free_gb)], check=False)
        if r.returncode == 0 and (out / "manifest-summary.json").exists():
            (out / "READY").write_text(time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()))
            print("ready", out.name, flush=True)
        else:
            print("build failed", out.name, r.returncode, flush=True)
            time.sleep(300)
        n += 1


if __name__ == "__main__":
    main()
