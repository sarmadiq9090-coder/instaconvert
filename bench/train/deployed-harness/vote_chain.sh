#!/usr/bin/env bash
# After the base deployed runs: deployed runs with NumB = r1 blend (reuse NumA/Indic), then single reads.
R=/home/user/ic-models/deployed/runs; D=/home/user/ic-models/data/v3; S=/home/user/ic-tools/harness_resume.sh
P=/home/user/v/bin/python; G=/home/user/instaconvert/bench/train/gate_v3.py; M=/home/user/ic-models/wise/r1_a0.7.onnx
/home/user/ic-tools/base_runs.sh
$S $D/gateB_num/labels.jsonl $R/r1w07_gateB_num.jsonl --kinds amount,date,serial --threads 3 --numb $M --reuse $R/base_gateB_num.jsonl
$S $D/calibB/labels.jsonl $R/r1w07_calibB.jsonl --kinds amount,date,serial --threads 3 --numb $M --reuse $R/base_calibB.jsonl
for m in /home/user/ic-models/arabic_PP-OCRv5_rec_mobile.onnx $M; do $P $G single $m $D calibB gateB_num gateB --threads 3 --cache /home/user/ic-models/reads; done
echo vote_chain done
