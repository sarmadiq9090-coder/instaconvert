"""HF PaddlePaddle ONNX -> opset 17 / IR 8, Constant nodes -> initializers, Identity nodes removed
by renaming their INPUT to their output name (so named tensors such as p2o.pd_op.add.100.0 and
conv2d_0.w_0 survive), 'character' metadata from inference.yml.
Usage: normalise_base.py inference.onnx inference.yml OUT.onnx"""
import sys, onnx, yaml
from onnx import version_converter
src, yml, out = sys.argv[1:]
m = version_converter.convert_version(onnx.load(src), 17)
g = m.graph
for n in list(g.node):
    if n.op_type == "Constant" and len(n.attribute) == 1 and n.attribute[0].name == "value":
        t = onnx.TensorProto(); t.CopyFrom(n.attribute[0].t); t.name = n.output[0]; g.initializer.append(t)
        g.node.remove(n)
io = {v.name for v in list(g.input) + list(g.output)}
for n in list(g.node):
    if n.op_type != "Identity":
        continue
    x, y = n.input[0], n.output[0]
    if x in io or y in io:
        continue
    g.node.remove(n)
    for k in g.node:
        for i, v in enumerate(k.input):
            if v == x: k.input[i] = y
        for i, v in enumerate(k.output):
            if v == x: k.output[i] = y
    for t in g.initializer:
        if t.name == x: t.name = y
m.ir_version = 8
del m.metadata_props[:]
ch = yaml.safe_load(open(yml))["PostProcess"]["character_dict"]
m.metadata_props.append(onnx.StringStringEntryProto(key="character", value="\n".join(ch)))
onnx.checker.check_model(m); onnx.save(m, out)
