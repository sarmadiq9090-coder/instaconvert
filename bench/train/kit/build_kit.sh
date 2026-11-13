#!/usr/bin/env bash
# Builds icx-eval-kit.zip (Windows 11 x64, no admin, no GPU): embeddable CPython 3.13.9, pinned win_amd64 wheels
# (extracted, no pip), the MSVC C++ runtime DLLs onnxruntime needs, the kit code, the Arabic filter lexicon and
# the reader models. Usage: build_kit.sh WORK_DIR  (inputs are read from /home/user/ic-models)
set -euo pipefail
W=${1:?work dir}; K=$(cd "$(dirname "$0")" && pwd); M=/home/user/ic-models
rm -rf "$W/icx-eval-kit"; mkdir -p "$W/icx-eval-kit"/{python,lib,app/models,app/data}
O="$W/icx-eval-kit"
unzip -q "$M/kit/python-3.13.9-embed-amd64.zip" -d "$O/python"
printf 'python313.zip\n.\n..\\lib\n..\\app\n' > "$O/python/python313._pth"
for whl in "$M"/kit/wheels/{numpy,onnxruntime,pillow,pypdfium2,python_bidi,fonttools}-*.whl; do unzip -q -o "$whl" -d "$O/lib"; done
unzip -q -j -o "$M"/kit/wheels/msvc_runtime-*.whl 'msvc_runtime-*.data/data/msvcp140.dll' 'msvc_runtime-*.data/data/msvcp140_1.dll' \
  'msvc_runtime-*.data/data/msvcp140_2.dll' -d "$O/python"
rm -rf "$O"/lib/*.dist-info/RECORD
cp "$K"/owner_eval.py "$K"/pdf_labels.py "$K"/textlib.py "$O/app/"
cp "$M/real/corpus/lexicon-ar.txt" "$O/app/data/"
cp "$M/wise/r6_a0.6.onnx" "$O/app/models/r6w.onnx"
cp "$M/blend_r1w_armE/blend_a0.5.onnx" "$O/app/models/armE05.onnx"
cp "$K/run.cmd" "$K/README-AR.txt" "$K/LICENCES.txt" "$O/"
(cd "$O" && find . -type f ! -name SHA256SUMS.txt -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS.txt)
(cd "$W" && rm -f icx-eval-kit.zip && zip -q -r -9 icx-eval-kit.zip icx-eval-kit)
ls -la "$W/icx-eval-kit.zip"; sha256sum "$W/icx-eval-kit.zip"
