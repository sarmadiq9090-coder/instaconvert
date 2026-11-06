#!/usr/bin/env bash
# foreground supervisor: pipeline A and B in parallel, wait for both (every step resumes)
cd /home/user/ic-models/deployed/runs
/home/user/ic-tools/vote_chain.sh >> vote_chain.log 2>&1 &
( cd /home/user/instaconvert && /home/user/v/bin/python bench/train/sweep_v3.py /home/user/ic-models/arabic_PP-OCRv5_rec_mobile.onnx \
    /home/user/ic-models/out_r4/ar5_r4.onnx /home/user/ic-models/data/v3 /home/user/ic-models/sweep_r4 \
    --base-devf-deployed /home/user/ic-models/deployed/runs/base_devf.jsonl --threads 2 >> /home/user/ic-models/sweep_r4.log 2>&1 ) &
wait
echo "run_all finished $(date -u)"
