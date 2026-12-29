#!/usr/bin/env python3
"""What nuvora-voice needs, with a check for every model: an input and the answer that the original model gives."""
import os, shutil, sys, numpy as np, onnxruntime as ort
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__))); import speech
W, O = os.environ["NPU_WORK"] + "/w", os.environ["NPU_WORK"] + "/out"; [shutil.rmtree(f"{O}/{x}", ignore_errors=True) for x in ("voices", "indic", "wake")]; f32 = lambda a, p: np.ascontiguousarray(a, dtype="<f4").tofile(p)
for v in ("kristin", "ryan", "cori", "alan", "xiao_ya", "priyamvada", "pratham", "bangla_1", "bangla_2"):
    d = f"{O}/voices/{v}"; os.makedirs(d); s = ort.InferenceSession(f"{W}/{v}/back.onnx"); lat = np.load(f"{W}/{v}/check.npz")["lat"]; x = np.zeros((120, 192), np.float32); x[:min(120, len(lat))] = lat[:120]
    f32(x, d + "/check.in"); f32(s.run(None, {s.get_inputs()[0].name: x.T[None, :, None]})[0], d + "/check.out")
    shutil.copy(f"{W}/{v}/back.rknn", d)
    if v != "bangla_2": shutil.copy(f"{W}/{v}/front.int8.onnx", d)
for l in ("hi", "bn"):
    d = f"{O}/indic/{l}"; os.makedirs(d); c = np.load(f"{W}/s_{l}/in.npz"); s = ort.InferenceSession(f"{W}/s_{l}/npu.onnx"); tok = [t.rstrip("\n").rsplit(" ", 1)[0] for t in open(f"{W}/s_{l}/tokens.txt", encoding="utf-8")]
    f32(np.concatenate([c["x"].ravel(), c["keep"].ravel()]), d + "/check.in"); fe = {i.name: c["x"] if tuple(i.shape) == c["x"].shape else c["keep"] for i in s.get_inputs()}
    open(d + "/check.txt", "w", encoding="utf-8").write(speech.letters(s.run(None, fe)[0].transpose(0, 2, 1)[0], tok) + "\n")
    shutil.copy(f"{W}/s_{l}/model.rknn", d); shutil.copy(f"{W}/s_{l}/tokens.txt", d)
d = O + "/wake"; os.makedirs(d)
for p in ("encoder", "decoder", "joiner"): shutil.copy(f"{W}/wake/{p}.rknn", d)
