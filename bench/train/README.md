# bench/train: synthetic training data, recipes and the held-out gate

Phases, gate rules and done criteria are in [PHASES.md](PHASES.md). Weights and datasets are never
committed. Keep them outside git (here `/home/user/ic-models/`); `results/` holds the gate JSON.

```sh
python -m venv v && v/bin/pip install --index-url https://download.pytorch.org/whl/cpu torch==2.9.1 torchvision==0.24.1
v/bin/pip install onnx onnxruntime pillow numpy python-bidi fonttools pyyaml && v/bin/pip install --no-deps onnx2torch
bash bench/train/fetch_fonts.sh                     # OFL fonts -> $IC_FONTS, sha256-checked against fonts.json
v/bin/python bench/train/test_validate.py           # validator == crates/numparse vectors

# base model: official Apache-2.0 export at a fixed revision, normalised (opset 17, initializers, `character` metadata).
# normalise_base.py refuses inputs that do not match its sha256 pins.
curl -LO https://huggingface.co/PaddlePaddle/arabic_PP-OCRv5_mobile_rec_onnx/resolve/14aaedcd75825982689ecf5cd64ab33ee083215a/inference.onnx
curl -LO https://huggingface.co/PaddlePaddle/arabic_PP-OCRv5_mobile_rec_onnx/resolve/14aaedcd75825982689ecf5cd64ab33ee083215a/inference.yml
v/bin/python bench/train/normalise_base.py inference.onnx inference.yml /home/user/ic-models/arabic_PP-OCRv5_rec_mobile.onnx  # sha256 95df45d3…1cf1

D=/home/user/ic-models/data/rec
v/bin/python bench/train/make_rec_data.py $D gate 6000    # gate fonts + gate seeds
v/bin/python bench/train/make_rec_data.py $D gate_vocab 1200   # gate fonts, held-out words (sizes must match the baseline)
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
checked at three widths. Method 2 has its generator and baselines here, but no training recipe:
the Paddle recipe was left out because it starts from `.pdparams` pickles. A new recipe needs a base
model in ONNX or safetensors.

`results/gate_base.json` measures the normalised Hugging Face export (sha256 `95df45d3…1cf1`), not the
model the app ships (`crates/models`, sha256 `c1192e63…9295`, RapidAI conversion, same file name).
Measure the shipped model before judging a candidate against it. These results are for development
only; only the CI gate writes `bench/accuracy.json` and `bench/gate/`.
