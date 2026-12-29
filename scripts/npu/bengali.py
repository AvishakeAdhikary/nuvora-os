#!/usr/bin/env python3
"""The Bengali Piper voice in the form sherpa-onnx wants, whole and int8 for the processor. Usage: bengali.py SOURCE OUT
SOURCE holds the voice's .onnx, .onnx.json, MODEL_CARD and an espeak-ng-data folder. It gets a tokens.txt."""
import json, os, shutil, sys
import onnx
from onnxruntime.quantization import QuantType, quantize_dynamic
s, d = sys.argv[1:3]; name = "/bn_BD-google-medium.onnx"; os.makedirs(d, exist_ok=True)
c = json.load(open(s + name + ".json", encoding="utf-8")); m = onnx.load(s + name); del m.metadata_props[:]
onnx.helper.set_model_props(m, {"model_type": "vits", "comment": "piper", "language": "Bengali", "voice": c["espeak"]["voice"], "has_espeak": "1", "n_speakers": str(c["num_speakers"]), "sample_rate": str(c["audio"]["sample_rate"])}); onnx.save(m, s + name)
open(s + "/tokens.txt", "w", encoding="utf-8").writelines(f"{k} {v[0]}\n" for k, v in c["phoneme_id_map"].items() if len(k) == 1)
quantize_dynamic(s + name, d + name, weight_type=QuantType.QUInt8, op_types_to_quantize=["MatMul", "Conv"], extra_options={"DefaultTensorType": 1})
assert {p.key for p in onnx.load(d + name).metadata_props} >= {"model_type", "voice", "has_espeak"}
for x in ("tokens.txt", "MODEL_CARD"): shutil.copy(f"{s}/{x}", d)
shutil.copytree(s + "/espeak-ng-data", d + "/espeak-ng-data", dirs_exist_ok=True)
