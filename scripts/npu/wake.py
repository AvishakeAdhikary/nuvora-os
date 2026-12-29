#!/usr/bin/env python3
"""The wake word model of sherpa-onnx for the NPU: encoder, decoder and joiner with fixed shapes, one recording at a time.
Then a recording through both versions, piece by piece, as the wake word listener does it."""
import glob, os, sys, wave
import numpy as np, onnx, onnxruntime as ort
from onnxsim import simplify
from rknn.api import RKNN
src, out = sys.argv[1], sys.argv[2]; os.makedirs(out, exist_ok=True); T = "chunk-16-left-64.onnx"
sess, sim = {}, {}
for part in ("encoder", "decoder", "joiner"):
    f = glob.glob(f"{src}/{part}-*{T}")[0]; m = onnx.load(f); meta = {p.key: p.value for p in m.metadata_props}
    for v in list(m.graph.input) + list(m.graph.output):
        for d in v.type.tensor_type.shape.dim:
            if d.dim_param == "N": d.dim_value = 1
    del m.graph.value_info[:]
    # Each downsampling step pads to an even length. With this fixed length the padding is empty, which shape inference gets wrong.
    for n in list(m.graph.node):
        if n.op_type == "Concat" and n.name.startswith("/downsample") and n.name.endswith("/Concat_1"):
            for u in m.graph.node:
                for k, i in enumerate(u.input):
                    if i == n.output[0]: u.input[k] = n.input[0]
            m.graph.node.remove(n)
    # the declared output shapes contradict a fixed batch: take the ones it really has
    z = {"tensor(float)": np.float32, "tensor(int64)": np.int64}; probe = onnx.ModelProto(); probe.CopyFrom(m)
    for v in probe.graph.output: v.type.tensor_type.ClearField("shape")
    q = ort.InferenceSession(probe.SerializeToString()); real = q.run(None, {i.name: np.zeros(i.shape, z[i.type]) for i in q.get_inputs()})
    for v, r in zip(m.graph.output, real): v.CopyFrom(onnx.helper.make_tensor_value_info(v.name, v.type.tensor_type.elem_type, r.shape))
    m, ok = simplify(m, overwrite_input_shapes={i.name: [d.dim_value or 1 for d in i.type.tensor_type.shape.dim] for i in m.graph.input}); assert ok
    onnx.save(m, f"{out}/{part}.onnx"); sess[part] = ort.InferenceSession(f"{out}/{part}.onnx")
    r = RKNN(verbose=False); r.config(target_platform="rk3566", optimization_level=3, custom_string=";".join(f"{k}={v}" for k, v in meta.items()))
    assert r.load_onnx(model=f"{out}/{part}.onnx") == 0 and r.build(do_quantization=False) == 0 and r.export_rknn(f"{out}/{part}.rknn") == 0
    r.init_runtime(); sim[part] = r
import kaldi_native_fbank as knf
w = wave.open(sorted(glob.glob(src + "/test_wavs/*0.wav"))[0]); x = np.frombuffer(w.readframes(w.getnframes()), np.int16).astype(np.float32) / 32768
o = knf.FbankOptions(); o.frame_opts.dither = 0; o.frame_opts.snip_edges = False; o.mel_opts.num_bins = 80; o.mel_opts.high_freq = -400; o.frame_opts.samp_freq = 16000
b = knf.OnlineFbank(o); b.accept_waveform(16000, x.tolist()); b.input_finished(); feat = np.stack([b.get_frame(i) for i in range(b.num_frames_ready)])
e = sess["encoder"]; dt = {"tensor(float)": np.float32, "tensor(int64)": np.int64}
st = [[np.zeros(i.shape, dt[i.type]) for i in e.get_inputs()[1:]] for _ in range(2)]; A, B, at = [], [], 0
while at + 45 <= len(feat) and len(A) < 14:
    p = feat[None, at:at + 45].astype(np.float32); at += 32
    a = e.run(None, dict(zip([i.name for i in e.get_inputs()], [p] + st[0]))); st[0] = a[1:]; A.append(a[0])
    q = [p] + st[1]; c = sim["encoder"].inference(inputs=q, data_format=["nchw"] * len(q)); st[1] = [v.astype(z.dtype).reshape(z.shape) for v, z in zip(c[1:], st[1])]; B.append(c[0].reshape(a[0].shape))
A, B = np.concatenate(A, 1)[0], np.concatenate(B, 1)[0]
ja, jb, y = [], [], [0, 0]; blank = 0
for u, v in zip(A, B):
    d1 = sess["decoder"].run(None, {"y": np.array([y])})[0]; d2 = sim["decoder"].inference(inputs=[np.array([y])])[0].reshape(d1.shape)
    n = [i.name for i in sess["joiner"].get_inputs()]; k1 = sess["joiner"].run(None, dict(zip(n, [u[None], d1])))[0]; k2 = sim["joiner"].inference(inputs=[v[None], d2])[0]
    t = int(k1.argmax()); ja.append(t); jb.append(int(k2.argmax()));
    if t != blank: y = [y[1], t]
names = [l.split()[0] + " " for l in open(src + "/tokens.txt", encoding="utf-8")]
d = np.abs(A - B); print("RESULT per step", np.round(d.max(1), 2)[:120].tolist(), "mean", float(d.mean()), "values over 0.1:", int((d > .1).sum()), "of", d.size)
print("RESULT encoder largest difference", float(np.abs(A - B).max()), "of", float(np.abs(A).max()), "| same choice", sum(a == b for a, b in zip(ja, jb)), "of", len(ja))
for j in (ja, jb): print("RESULT heard", "".join(names[t] for t in j if t).replace("▁", " "))
print("RESULT", {p: os.path.getsize(f"{out}/{p}.rknn") for p in sim})
