"""WiSE-FT: weight-space blend of a base recogniser and its fine-tune (same graph).
w = (1 - alpha) * base + alpha * finetuned, for every float initializer that differs.
usage: python bench/train/blend_onnx.py BASE.onnx FT.onnx ALPHA OUT.onnx
Pick alpha on the DEV split (rec_gate.py --split dev), never on the gate."""
import json, sys
import numpy as np, onnx
from onnx import numpy_helper

base, ft, alpha, out = sys.argv[1], sys.argv[2], float(sys.argv[3]), sys.argv[4]
b = {i.name: numpy_helper.to_array(i) for i in onnx.load(base).graph.initializer}
m = onnx.load(ft)
n = 0
for init in m.graph.initializer:
    w = numpy_helper.to_array(init)
    v = b.get(init.name)
    if v is not None and v.dtype == np.float32 and v.shape == w.shape and not np.array_equal(v, w):
        init.CopyFrom(numpy_helper.from_array(((1 - alpha) * v + alpha * w).astype(np.float32), init.name)); n += 1
meta = [p for p in m.metadata_props if p.key != "instaconvert_blend"]
del m.metadata_props[:]; m.metadata_props.extend(meta)
m.metadata_props.append(onnx.StringStringEntryProto(key="instaconvert_blend", value=json.dumps({"alpha": alpha, "tensors": n})))
onnx.checker.check_model(m); onnx.save(m, out)
print(f"blended {n} tensors at alpha {alpha} -> {out}")
