#!/usr/bin/env bash
S=/home/user/ic-tools/harness_resume.sh
$S /home/user/ic-models/data/v3/devf/labels.jsonl /home/user/ic-models/deployed/runs/base_devf.jsonl --kinds amount,date,serial --threads 3
$S /home/user/ic-models/data/v3/gateB_num/labels.jsonl /home/user/ic-models/deployed/runs/base_gateB_num.jsonl --kinds amount,date,serial --threads 3
$S /home/user/ic-models/data/v3/calibB/labels.jsonl /home/user/ic-models/deployed/runs/base_calibB.jsonl --kinds amount,date,serial --threads 3
