#!/usr/bin/env python3
"""back.onnx to back.rknn for the RK3566, and the simulator's sound against the original's."""
import os, sys
import numpy as np
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from rknn.api import RKNN
import voice
d = sys.argv[1]; r = RKNN(verbose=False); r.config(target_platform="rk3566", optimization_level=3)
assert r.load_onnx(model=d + "/back.onnx") == 0 and r.build(do_quantization=False) == 0 and r.export_rknn(d + "/back.rknn") == 0
r.init_runtime(); c = np.load(d + "/check.npz")
got = voice.sound(lambda x: r.inference(inputs=[x], data_format="nchw")[0], c["lat"], int(c["up"]))
print(f"RESULT {d}: NPU simulator against original {voice.snr(c['whole'], got):.1f} dB, {os.path.getsize(d + '/back.rknn') / 1e6:.1f} MB")
