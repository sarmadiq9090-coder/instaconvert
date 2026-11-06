#!/usr/bin/env bash
# Start the training-eval pipelines if they are not running (idempotent; every step resumes).
# A: base deployed runs -> r1 blend deployed runs -> single reads   B: r4 devf alpha sweep
cd /home/user/ic-models/deployed/runs
if ! pgrep -f vote_chain.sh >/dev/null && ! grep -q "vote_chain done" vote_chain.log 2>/dev/null; then
  setsid nohup /home/user/ic-tools/vote_chain.sh >> vote_chain.log 2>&1 < /dev/null & echo "started A"
fi
if ! pgrep -f sweep_v3.py >/dev/null && [ ! -f /home/user/ic-models/sweep_r4/sweep.json ]; then
  cd /home/user/instaconvert && setsid nohup /home/user/v/bin/python bench/train/sweep_v3.py /home/user/ic-models/arabic_PP-OCRv5_rec_mobile.onnx \
    /home/user/ic-models/out_r4/ar5_r4.onnx /home/user/ic-models/data/v3 /home/user/ic-models/sweep_r4 \
    --base-devf-deployed /home/user/ic-models/deployed/runs/base_devf.jsonl --threads 2 >> /home/user/ic-models/sweep_r4.log 2>&1 < /dev/null & echo "started B"
fi
