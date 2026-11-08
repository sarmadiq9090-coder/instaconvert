"""Add characters to a PP-OCR recogniser's CTC head (ONNX): new columns in the last MatMul weight and the
bias feeding the logits tensor, initialised small (bias -5, so they start near zero probability), and the
'character' metadata extended. Used to make PP-OCRv3 Arabic (161 classes) read ٠ ٫ ٬ ، etc. before
fine-tuning it as an independent second reader.
usage: python bench/train/extend_vocab.py IN.onnx OUT.onnx LOGITS_TENSOR CHARS_FILE"""
import sys, numpy as np, onnx
from onnx import numpy_helper

src, out, logits, chars_file = sys.argv[1:]
m = onnx.load(src)
meta = dict((p.key, p.value) for p in m.metadata_props)
old = meta["character"].splitlines()
want = [c for c in open(chars_file, encoding="utf-8").read().split("\n") if c and c not in old and c != " "]
prod = {o: n for n in m.graph.node for o in n.output}
add = prod[logits]; assert add.op_type == "Add", add.op_type
inits = {i.name: i for i in m.graph.initializer}
bias_name = [x for x in add.input if x in inits][0]
mm = prod[[x for x in add.input if x not in inits][0]]; assert mm.op_type == "MatMul"
w_name = [x for x in mm.input if x in inits][0]
W, b = numpy_helper.to_array(inits[w_name]), numpy_helper.to_array(inits[bias_name])
k = len(want)
# CTC classes: [blank] + old + [space]; the new classes go after the space so old indices are unchanged
rng = np.random.default_rng(0)
W2 = np.concatenate([W, rng.normal(0, 0.01, (W.shape[0], k)).astype(W.dtype)], axis=1)
b2 = np.concatenate([b, np.full(k, -5.0, b.dtype)])
inits[w_name].CopyFrom(numpy_helper.from_array(W2, w_name)); inits[bias_name].CopyFrom(numpy_helper.from_array(b2, bias_name))
# keep the decoder layout [blank] + chars + [space]: the space moves to the end, after the new chars
chars = old + want
# the old space column (index len(old)+1) must become the last column
order = list(range(len(old) + 1)) + list(range(len(old) + 2, len(old) + 2 + k)) + [len(old) + 1]
W3, b3 = W2[:, order], b2[order]
inits[w_name].CopyFrom(numpy_helper.from_array(W3, w_name)); inits[bias_name].CopyFrom(numpy_helper.from_array(b3, bias_name))
for v in list(m.graph.value_info) + list(m.graph.output):  # drop stale class-dim shapes
    t = v.type.tensor_type
    if t.HasField("shape") and t.shape.dim and t.shape.dim[-1].dim_value == W.shape[1]:
        t.shape.dim[-1].Clear(); t.shape.dim[-1].dim_param = "C"
del m.metadata_props[:]
m.metadata_props.append(onnx.StringStringEntryProto(key="character", value="\n".join(chars)))
onnx.checker.check_model(m); onnx.save(m, out)
print(f"classes {W.shape[1]} -> {W3.shape[1]} (+{k}): {''.join(want)}")
