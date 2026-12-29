#!/usr/bin/env python3
"""Prepares the fixed model for the 16-bit floats of the NPU, converts it, and compares the simulator with it."""
import sys, os, time, numpy as np, onnx, onnx.utils, onnxruntime as ort
from onnx import helper as h
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__))); import speech
d, tok = sys.argv[1], sys.argv[2]; m = onnx.load(d + "/fixed.onnx"); g = m.graph
# Written-out layer normalisation squares its values, which overflows the NPU's 16-bit floats. One LayerNormalization node does not.
prod = {o: n for n in g.node for o in n.output}; use = {}
for n in g.node:
    for i in n.input: use.setdefault(i, []).append(n)
drop, made = set(), {}
for dv in [n for n in g.node if n.op_type == "Div"]:
    sq = prod.get(dv.input[1]); sb = prod.get(dv.input[0])
    if not (sq and sb and sq.op_type == "Sqrt" and sb.op_type == "Sub"): continue
    ad = prod[sq.input[0]]; mean2 = prod[next(i for i in ad.input if i in prod)]; pw = prod[mean2.input[0]]; mean = prod[sb.input[1]]
    mu = use[dv.output[0]][0]; fin = use[mu.output[0]][0]; assert mu.op_type == "Mul" and fin.op_type == "Add" and mean.op_type == mean2.op_type == "ReduceMean", (mu.op_type, fin.op_type)
    sc = next(i for i in mu.input if i != dv.output[0]); bi = next(i for i in fin.input if i != mu.output[0])
    made[id(fin)] = h.make_node("LayerNormalization", [sb.input[0], sc, bi], [fin.output[0]], axis=-1, epsilon=1e-5); drop |= {id(x) for x in (dv, sq, ad, mean2, pw, mean, sb, mu)}
if made:
    ns = [made.get(id(n), n) for n in g.node if id(n) not in drop]; del g.node[:]; g.node.extend(ns)
    for o in m.opset_import:
        if o.domain in ("", "ai.onnx"): o.version = max(17, o.version)
    del g.value_info[:]; m = onnx.shape_inference.infer_shapes(m)
# Only the likeliest letter of each step is needed. So the probabilities go, and so do the letters of other languages.
from onnx import numpy_helper as nh, TensorProto as T
ini = {i.name: i for i in m.graph.initializer}; last = [n for n in m.graph.node if n.op_type == "Conv"][-1]; w, b = nh.to_array(ini[last.input[1]]), nh.to_array(ini[last.input[2]])
use_ = np.arange(len(b)); all_tokens = [l.rstrip("\n").rsplit(" ", 1)[0] for l in open(tok, encoding="utf-8")]
for i in m.graph.initializer:
    a = nh.to_array(i)
    if a.size == len(b) and a.dtype == np.float32 and a.min() < -1e30: use_ = np.where(a.ravel() > -1e30)[0]
print("RESULT letters kept", len(use_), "of", len(b)); assert use_[-1] == len(b) - 1
for n_, a in ((last.input[1], w[use_]), (last.input[2], b[use_])): ini[n_].CopyFrom(nh.from_array(a.copy(), n_))
del m.graph.output[:]; m.graph.output.append(h.make_tensor_value_info(last.output[0], T.FLOAT, [1, len(use_), 250])); del m.graph.value_info[:]
onnx.save(m, d + "/tmp.onnx"); onnx.utils.extract_model(d + "/tmp.onnx", d + "/tmp.onnx", ["audio_signal", "keep"], [last.output[0]], check_model=False); m = onnx.load(d + "/tmp.onnx")
kept = [all_tokens[i] for i in use_]; open(d + "/tokens.txt", "w", encoding="utf-8", newline="\n").write("".join(f"{t} {i}\n" for i, t in enumerate(kept)))
print(d, "layer norms put together:", len(made)); onnx.save(m, d + "/npu.onnx")
c = np.load(d + "/in.npz"); fe = {"audio_signal": c["x"], "keep": c["keep"]}; s = ort.InferenceSession(d + "/npu.onnx"); s = s if s.get_inputs()[0].name in fe else s
want = s.run(None, {s.get_inputs()[0].name: c["x"], "keep": c["keep"]})[0]
from rknn.api import RKNN
r = RKNN(verbose=False); r.config(target_platform="rk3566", optimization_level=3)
assert r.load_onnx(model=d + "/npu.onnx") == 0 and r.build(do_quantization=False) == 0 and r.export_rknn(d + "/model.rknn") == 0
print("RESULT built", d, os.path.getsize(d + "/model.rknn") >> 20, "MB", flush=True)
r.init_runtime(); t = time.time(); got = r.inference(inputs=[c["x"], c["keep"]], data_format=["nchw", "nchw"])[0].reshape(want.shape)
tokens = kept; want, got = want.transpose(0, 2, 1), got.transpose(0, 2, 1); n = (int(c["n"]) + 3) // 4
print("RESULT", d, "largest difference", float(abs(got[:, :n] - want[:, :n]).max()), "\n original :", speech.letters(want[0], tokens), "\n simulator:", speech.letters(got[0], tokens), "\n", round(time.time() - t), "s")
