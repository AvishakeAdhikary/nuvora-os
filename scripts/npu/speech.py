#!/usr/bin/env python3
"""An int8 IndicConformer (audio features to letters) as a plain fixed-length model for the NPU, and the features it wants."""
import os, sys
import numpy as np, onnx
from onnx import TensorProto as T, helper as h, numpy_helper as nh
FRAMES = 1000


def unquantise(m):
    """Dynamic int8 arithmetic back to ordinary float arithmetic: the scale of the input becomes 1, the weights keep theirs."""
    g = m.graph; ini = {i.name: i for i in g.initializer}; out = []; new = {}
    for n in g.node:
        if n.op_type == "DynamicQuantizeLinear":
            out.append(h.make_node("Identity", [n.input[0]], [n.output[0]]))
            new[n.output[1]] = np.array(1, np.float32)
        elif n.op_type in ("MatMulInteger", "ConvInteger"):
            w = n.input[1]
            if w in ini:
                a = nh.to_array(ini[w]).astype(np.float32)
                if len(n.input) > 3 and n.input[3]:
                    zp = nh.to_array(ini[n.input[3]]).astype(np.float32)
                    a = a - (zp.reshape([-1] + [1] * (a.ndim - 1)) if n.op_type == "ConvInteger" and zp.ndim else zp)
                new[w + "_f"] = a; w = w + "_f"
            c = h.make_node("MatMul" if n.op_type == "MatMulInteger" else "Conv", [n.input[0], w], [n.output[0]]); c.attribute.extend(n.attribute); out.append(c)
        else: out.append(n)
    del g.node[:]; g.node.extend(out); used = {i for n in g.node for i in n.input}
    keep = [i for i in g.initializer if i.name in used]; del g.initializer[:]; g.initializer.extend(keep); g.initializer.extend(nh.from_array(v, k) for k, v in new.items() if k in used); del g.value_info[:]
    return m


def fixed(m, frames=FRAMES):
    from onnxsim import simplify
    a, l = m.graph.input
    m.graph.initializer.append(nh.from_array(np.array([frames], np.int64), l.name)); m.graph.input.remove(l)
    s, ok = simplify(m, overwrite_input_shapes={a.name: [1, 80, frames]}); assert ok
    return masked(s, frames // 4)


def masked(m, steps):
    """Short recordings are padded. The model must not listen to the padding, so a second input says which steps count (1) or not (0)."""
    g = m.graph; ini = {i.name: nh.to_array(i) for i in g.initializer}; ini.update({n.output[0]: nh.to_array(n.attribute[0].t) for n in g.node if n.op_type == "Constant"}); out = []; seen = {"attention": 0, "sound": 0}
    users = {}
    for n in g.node:
        for i in n.input: users.setdefault(i, []).append(n)
    g.input.append(h.make_tensor_value_info("keep", T.FLOAT, [1, 1, steps]))
    g.initializer.extend([nh.from_array(np.array([1, 1, 1, steps], np.int64), "k_shape"), nh.from_array(np.array(1, np.float32), "k_one"), nh.from_array(np.array(1e4, np.float32), "k_big")])
    out += [h.make_node("Sub", ["keep", "k_one"], ["k_a"]), h.make_node("Mul", ["k_a", "k_big"], ["k_b"]), h.make_node("Reshape", ["k_b", "k_shape"], ["k_bias"])]
    for n in g.node:
        if n.op_type != "Where": out.append(n); continue
        v = float(np.ravel(ini[n.input[1]])[0]); x = n.input[2]
        if v < -1000: out.append(h.make_node("Add", [x, "k_bias"], [n.output[0]])); seen["attention"] += 1
        elif any(u.op_type == "MatMul" for u in users[n.output[0]]): out.append(h.make_node("Identity", [x], [n.output[0]]))  # after the softmax these weights are zero already
        else: out.append(h.make_node("Mul", [x, "keep"], [n.output[0]])); seen["sound"] += 1
    assert seen["attention"] == seen["sound"] == 17, seen
    del g.node[:]; g.node.extend(out); del g.value_info[:]; onnx.checker.check_model(m); return m


def keep(n, steps=FRAMES // 4):
    return (np.arange(steps) < (n + 3) // 4).astype(np.float32)[None, None]


def mel():
    f = lambda m: np.where(m < 15, m * 200 / 3, 1000 * np.exp((m - 15) * np.log(6.4) / 27)); top = 15 + np.log(8) / (np.log(6.4) / 27)
    p = f(np.linspace(0, top, 82)); k = np.arange(257) * 16000 / 512
    return np.stack([np.maximum(0, np.minimum((k - a) / (b - a), (c - k) / (c - b))) * 2 / (c - a) for a, b, c in zip(p, p[1:], p[2:])])


def features(x):
    x = np.append(x[0], x[1:] - 0.97 * x[:-1]); w = np.pad(0.5 - 0.5 * np.cos(2 * np.pi * np.arange(400) / 399), 56)
    n = len(x) // 160; x = np.pad(x, 256); s = np.stack([np.abs(np.fft.rfft(x[i * 160:i * 160 + 512] * w)) ** 2 for i in range(n)])
    v = np.log(s @ mel().T + 2 ** -24); return ((v - v.mean(0)) / (v.std(0, ddof=1) + 1e-5)).T.astype(np.float32)


def letters(p, tokens):
    b = p.argmax(-1); last = -1; o = []
    for t in b:
        if t != last and t != len(tokens) - 1: o.append(tokens[t])
        last = t
    return "".join(o).replace("▁", " ").strip()


def cer(a, b):
    d = list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        q = d[0]; d[0] = i
        for j, y in enumerate(b, 1): q, d[j] = d[j], min(d[j] + 1, d[j - 1] + 1, q + (x != y))
    return d[-1] / max(1, len(a))
