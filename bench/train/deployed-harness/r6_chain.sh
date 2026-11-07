#!/usr/bin/env bash
R=/home/user/ic-models/deployed/runs; D=/home/user/ic-models/data/v3; S=/home/user/ic-tools/harness_resume.sh; M=/home/user/ic-models/wise/r6_a0.6.onnx
$S $D/gateB_num/labels.jsonl $R/r6w06_gateB_num.jsonl --kinds amount,date,serial --threads 4 --numb $M --reuse $R/base_gateB_num.jsonl
$S $D/calibB/labels.jsonl $R/r6w06_calibB.jsonl --kinds amount,date,serial --threads 4 --numb $M --reuse $R/base_calibB.jsonl
cd /home/user/instaconvert && /home/user/v/bin/python bench/train/gate_v3.py vote $D bench/train/results/vote_v3_r6.json \
  --group G1_r1w=$R/r1w07_calibB.jsonl,$R/r1w07_gateB_num.jsonl --group G1b_r6w=$R/r6w06_calibB.jsonl,$R/r6w06_gateB_num.jsonl 2>&1 | grep -v W:onnx
echo r6_chain done
