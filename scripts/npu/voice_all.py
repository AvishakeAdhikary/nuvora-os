#!/usr/bin/env python3
"""One voice, complete: split, make the front small, convert the back, and write what nuvora-voice needs."""
import os, subprocess, sys
from onnxruntime.quantization import quantize_dynamic, QuantType
src, name = sys.argv[1], sys.argv[2]; sid = sys.argv[3:4]; here = os.path.dirname(os.path.abspath(__file__)); d = os.environ["NPU_WORK"] + "/w/" + name
env = {**os.environ, "NV": "120,16,10,16,1"}
f = next(x for x in os.listdir(src) if x.endswith(".onnx"))
subprocess.run([sys.executable, here + "/voice.py", f"{src}/{f}", d, *sid], check=True, env=env)
subprocess.run([sys.executable, here + "/voice_convert.py", d], check=True, env=env, stdout=open(d + "/log", "w"), stderr=subprocess.STDOUT)
log = open(d + "/log").read(); print([l for l in log.splitlines() if "RESULT" in l], "over the limit:", log.count("exceeds the limit"))
import onnx
meta = onnx.load(d + "/front.onnx").metadata_props
quantize_dynamic(d + "/front.onnx", d + "/front.int8.onnx", weight_type=QuantType.QUInt8, op_types_to_quantize=["MatMul", "Conv"], extra_options={"DefaultTensorType": 1})
m = onnx.load(d + "/front.int8.onnx")
if not m.metadata_props: m.metadata_props.extend(meta); onnx.save(m, d + "/front.int8.onnx")
print("RESULT", name, "front", os.path.getsize(d + "/front.int8.onnx") >> 20, "MB", {p.key: p.value for p in m.metadata_props})
