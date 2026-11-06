# bench/train: synthetic training data, recipes and the held-out gate

Phases, gate rules and done criteria are in [PHASES.md](PHASES.md). Weights and datasets are never
committed. Keep them outside git (here `/home/user/ic-models/`); `results/` holds the gate JSON.

```sh
python -m venv v && v/bin/pip install --index-url https://download.pytorch.org/whl/cpu torch==2.9.1 torchvision==0.24.1
v/bin/pip install onnx onnxruntime pillow numpy python-bidi fonttools && v/bin/pip install --no-deps onnx2torch
bash bench/train/fetch_fonts.sh                     # OFL fonts -> $IC_FONTS, sha256-checked against fonts.json
v/bin/python bench/train/test_validate.py           # validator == crates/numparse vectors

# base model: official Apache-2.0 export, normalised (opset 17, initializers, `character` metadata)
curl -LO https://huggingface.co/PaddlePaddle/arabic_PP-OCRv5_mobile_rec_onnx/resolve/main/inference.onnx   # sha256 799113eb…a59110
curl -LO https://huggingface.co/PaddlePaddle/arabic_PP-OCRv5_mobile_rec_onnx/resolve/main/inference.yml
v/bin/python bench/train/normalise_base.py inference.onnx inference.yml /home/user/ic-models/arabic_PP-OCRv5_rec_mobile.onnx  # sha256 95df45d3…1cf1

D=/home/user/ic-models/data/rec
v/bin/python bench/train/make_rec_data.py $D gate 6000    # gate fonts + gate seeds
v/bin/python bench/train/make_rec_data.py $D calib 3000   # calib fonts (tau only)
v/bin/python bench/train/make_rec_data.py $D train 30000  # train fonts
v/bin/python bench/train/rec_gate.py BASE.onnx $D results/gate_base.json
v/bin/python bench/train/finetune_rec.py $D NEW.onnx --epochs 8
v/bin/python bench/train/rec_gate.py NEW.onnx $D results/gate_new.json --baseline results/gate_base.json   # ACCEPT / REJECT

v/bin/python bench/train/layout/gen_pages.py /home/user/ic-models/data/pages gate 400
v/bin/python bench/train/layout/eval_layout.py /home/user/ic-models/data/pages/gate results/layout_baseline.json
```

Method 1 (recogniser) trains on CPU: the PP-OCR backbone is frozen and runs once per crop in
onnxruntime, and only the neck + CTC head (~0.66 M parameters with the matmul weights) is trained
in PyTorch after an ONNX → PyTorch conversion. The trained tensors are written back into a copy of
the original ONNX, so the graph, the I/O and the `character` metadata are unchanged, and parity is
checked at three widths. Method 2 (SLANet_plus, PP-DocLayout) needs Paddle and a GPU: see
[kaggle/layout_table_finetune.ipynb](kaggle/layout_table_finetune.ipynb).

## Phase-2 data: letters, official correspondence, forms, phone photos

```sh
D=/path/to/data
v/bin/python bench/train/make_rec_data.py $D gate2 8000      # new kinds + phone photos, gate fonts
v/bin/python bench/train/make_rec_data.py $D calib2 4000     # the same, calib fonts (tau2 only)
v/bin/python bench/train/make_rec_data.py $D val_vocab 1200  # model selection: train fonts, its own held-out words
v/bin/python bench/train/make_rec_data.py $D/r1 train 300000 --phase 2 --phone 0.25 --occlude 0.15 --random 0.3 \
    --boost indic=2,dots=2,zeros=2,bidi=2
# 8 GB GPU: --max-px 24000 --amp peaks at 5.6 GB. Fixed --bs 32 or 48 pages GPU memory on Windows and runs 8x slower
v/bin/python bench/train/finetune_rec.py $D/r1 NEW.onnx --base BASE.onnx --full --amp --max-px 24000 --workers 8 --epochs 60 --hours 3 \
    --lr 1.5e-4 --l2sp 1e-3 --val 3000 --eval-bs 32 --val-vocab $D
v/bin/python bench/train/rec_gate.py NEW.onnx $D results/gate_new.json --baseline results/gate_local_base_shipped.json \
    --baseline results/gate_local_base_hf.json --dump reads.jsonl
```

- `calib`, `gate` and `gate_vocab` stay phase 1 and scan-only, byte for byte (`make_rec_data.py` refuses other
  options for them). `gate2` is scored apart in the same JSON, with `tau2` fitted on calib + calib2; the frozen gate
  keeps its calib-only `tau`. New rows: `doc_type` for the four new templates, `profile:phone|scan`, and
  `deco:dotted|dashed|rule|box|comb|checkbox`. In `gate2` a phase-1 document is always a phone photo.
- `val_vocab` picks the checkpoint during training. Its words are in no template and in no gate (asserted). Never pass
  `gate_vocab` to `--val-vocab`: the gate's words must not choose the model.
- Form leaders are image-side only: the label is `label value`, and the dots, rules, boxes and comb cells are not text.
  Checkbox state is text (`□ ☑ ☒`, all in the recogniser's dictionary).
- Filled values use hand-like OFL fonts from the train split (`HANDLIKE`). No gate font looks like them, so these have
  no held-out row yet.
- Rules v3: `devf_report.py` gives the single-configuration numbers on `devf`, the rule 8 early-stop check and no verdict.
  `gate-A` and `gate2` (`rec_gate.py`) are reports only. `gateB` and the deployed configuration stay with the council.
- Pause and resume: `--save-minutes M --resume --hours H`; create `OUT.pause` to save and exit with code 75, then run the
  same command again. State is `OUT.state.npz` (arrays and JSON, no pickle).
- Windows: put fribidi on `PATH` (Pillow's raqm loads it at run time) and run Python with `-X utf8`.
