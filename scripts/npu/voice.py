#!/usr/bin/env python3
"""Splits a Piper voice into two models.
front.onnx: text to latent. sherpa-onnx runs it on the processor and passes the latent on as if it were sound.
back.onnx:  latent to sound, all convolutions, for the NPU. The RK3566 handles at most 8191 values in a row, so the
            last and longest stage works on five overlapping tiles, stacked as rows of one picture."""
import os, sys
import numpy as np, onnx, onnxruntime as ort
from onnx import TensorProto as T, helper as h, numpy_helper as nh, utils
FRAMES, EDGE, TILES, OVER, CUT = (int(x) for x in os.environ.get("NV", "120,16,5,16,1").split(","))


def front(m, z, out):
    t = onnx.ModelProto(); t.CopyFrom(m); g = t.graph; h.set_model_props(t, {p.key: p.value for p in m.metadata_props})
    g.initializer.append(nh.from_array(np.array([1, 1, -1], np.int64), "nv_shape"))
    g.node.extend([h.make_node("Transpose", [z], ["nv_t"], perm=[0, 2, 1], name="nv_t"), h.make_node("Reshape", ["nv_t", "nv_shape"], ["latent"], name="nv_r")])
    del g.output[:]; g.output.append(h.make_tensor_value_info("latent", T.FLOAT, [1, 1, None]))
    onnx.save(t, out + "/tmp.onnx")
    utils.extract_model(out + "/tmp.onnx", out + "/front.onnx", [i.name for i in g.input], ["latent"], check_model=False)
    os.remove(out + "/tmp.onnx")
    f = onnx.load(out + "/front.onnx"); del f.metadata_props[:]; h.set_model_props(f, {p.key: p.value for p in m.metadata_props}); onnx.save(f, out + "/front.onnx")


def constants(m, names, sid):
    """Values that depend on the speaker only."""
    b = onnx.ModelProto(); b.CopyFrom(m); del b.metadata_props[:]
    for o in names: b.graph.output.append(h.make_empty_tensor_value_info(o))
    r = ort.InferenceSession(b.SerializeToString()).run(names, {"input": np.array([[1, 5, 2]]), "input_lengths": np.array([3]), "scales": np.array([.6, 1, .8], np.float32), "sid": np.array([sid])})
    return dict(zip(names, r))


def back(m, z, out, sid):
    g = m.graph; ini = {i.name: nh.to_array(i) for i in g.initializer}; prod = {o: n for n in g.node for o in n.output}
    dec = [n for n in g.node if n.name.startswith("/dec")]
    for n in dec:
        if n.op_type == "Constant": ini[n.output[0]] = nh.to_array(n.attribute[0].t)
    dec = [n for n in dec if n.op_type != "Constant"]
    made = {o for n in dec for o in n.output}
    more = sorted({i for n in dec for i in n.input if i and i not in ini and i not in made} - {z})
    if more: ini.update(constants(m, more, sid))
    last = [i for i, n in enumerate(dec) if n.op_type == "ConvTranspose"][-CUT]
    cut = dec[last].input[0]
    up = int(np.prod([next(a.ints[0] for a in n.attribute if a.name == "strides") for n in dec[last:] if n.op_type == "ConvTranspose"]))
    wide = FRAMES * (256 // up); step = wide // TILES; w = step + 2 * OVER
    assert wide + 2 * OVER <= 8191 and w * up <= 8191
    nodes, init = [], {}
    def const(name, a): init[name] = a; return name
    for i, n in enumerate(dec):
        n = onnx.NodeProto.FromString(n.SerializeToString())
        if i == last:
            nodes.append(h.make_node("Pad", [cut, const("nv_pad", np.array([0, 0, 0, OVER, 0, 0, 0, OVER], np.int64))], ["nv_p"], mode="constant"))
            for k in range(TILES):
                nodes.append(h.make_node("Slice", ["nv_p", const(f"nv_a{k}", np.array([k * step], np.int64)), const(f"nv_b{k}", np.array([k * step + w], np.int64)), const("nv_x", np.array([3], np.int64))], [f"nv_s{k}"]))
            nodes.append(h.make_node("Concat", [f"nv_s{k}" for k in range(TILES)], ["nv_tiles"], axis=2)); n.input[0] = "nv_tiles"
        if n.op_type in ("Conv", "ConvTranspose"):
            if n.input[0] in ini: const(n.input[0], ini[n.input[0]][:, :, None, :])  # the speaker, in files with several
            for a in list(n.attribute):
                if a.name in ("strides", "dilations", "kernel_shape", "output_padding"): v = [0 if a.name == "output_padding" else 1, a.ints[0]]
                elif a.name == "pads": v = [0, a.ints[0], 0, a.ints[1]]
                else: continue
                del a.ints[:]; a.ints.extend(v)
            const(n.input[1], ini[n.input[1]][:, :, None, :])
            if len(n.input) > 2: const(n.input[2], ini[n.input[2]])
        else:
            for x in n.input:
                if x in ini: const(x, ini[x][:, :, None, :] if ini[x].ndim == 3 else ini[x])
        nodes.append(n)
    o = dec[-1].output[0]
    gr = h.make_graph(nodes, "back", [h.make_tensor_value_info(z, T.FLOAT, [1, 192, 1, FRAMES])], [h.make_tensor_value_info(o, T.FLOAT, [1, 1, TILES, w * up])], [nh.from_array(np.ascontiguousarray(v), k) for k, v in init.items()])
    mm = h.make_model(gr, opset_imports=[h.make_opsetid("", 13)]); mm.ir_version = 8
    onnx.checker.check_model(mm); onnx.save(mm, out + "/back.onnx"); return up


def sound(run, lat, up):
    """What nuvora-voice does with the NPU: pieces of the latent, then the tiles put together again."""
    step, got = FRAMES - 2 * EDGE, []
    pad = np.vstack([np.zeros((EDGE, 192), np.float32), lat, np.zeros((FRAMES, 192), np.float32)])
    for i in range(0, len(lat), step):
        t = run(pad[i:i + FRAMES].T[None, :, None].astype(np.float32)).reshape(TILES, -1)[:, OVER * up:-OVER * up].reshape(-1)
        got.append(t[EDGE * 256:-EDGE * 256])
    return np.concatenate(got)[:len(lat) * 256]


def snr(a, b): return 10 * np.log10((a ** 2).mean() / ((a - b) ** 2).mean())


if __name__ == "__main__":
    src, out, sid = sys.argv[1], sys.argv[2], int(sys.argv[3]) if len(sys.argv) > 3 else None
    os.makedirs(out, exist_ok=True); m = onnx.load(src); z = next(n for n in m.graph.node if "/dec/conv_pre" in n.name and n.op_type == "Conv").input[0]
    front(m, z, out); up = back(m, z, out, sid)
    np.random.seed(1); ids = np.random.randint(3, 60, (1, 150)); ids[0, 1::2] = 0
    fe = {"input": ids.astype(np.int64), "input_lengths": np.array([150]), "scales": np.array([0, 1, 0], np.float32)}
    if any(i.name == "sid" for i in m.graph.input): fe["sid"] = np.array([sid or 0])
    whole = ort.InferenceSession(src).run(None, fe)[0].reshape(-1); lat = ort.InferenceSession(out + "/front.onnx").run(None, fe)[0].reshape(-1, 192)
    np.savez(out + "/check.npz", whole=whole, lat=lat, up=up)
    s = ort.InferenceSession(out + "/back.onnx"); print(f"{out}: {len(lat)} frames, in pieces against whole: {snr(whole, sound(lambda x: s.run(None, {z: x})[0], lat, up)):.1f} dB")
