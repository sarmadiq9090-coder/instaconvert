#!/usr/bin/env bash
# deployed text reads (the app's Text slot) on gateB text + vocab for base, r1 blend, r6 blend
R=/home/user/ic-models/deployed/runs; D=/home/user/ic-models/data/v3; H=/home/user/ic-models/deployed/target2/release/deployed-harness
for m in base:/home/user/ic-models/arabic_PP-OCRv5_rec_mobile.onnx r1w07:/home/user/ic-models/wise/r1_a0.7.onnx r6w06:/home/user/ic-models/wise/r6_a0.6.onnx; do
  n=${m%%:*}; f=${m#*:}
  for s in gateB gateB_vocab; do
    o=$R/${n}_${s}.text.jsonl; [ -s "$o" ] && [ "$(wc -l < $o)" -eq "$(wc -l < $D/$s/labels.jsonl)" ] && continue
    $H --labels $D/$s/labels.jsonl --text --numb $f --out $o.part --threads 4 >/dev/null 2>&1 && mv $o.part $o
  done
done
echo text_chain done
