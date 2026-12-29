#!/usr/bin/env python3
"""Makes the Hindi or Bengali recognition a model of fixed length, and compares it with the original on real recordings."""
import sys, os, csv, numpy as np, onnx, onnxruntime as ort, soundfile as sf
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__))); import speech
lang, src, tok, tsv, wavs = sys.argv[1:6]; os.makedirs("s_" + lang, exist_ok=True)
m = speech.fixed(speech.unquantise(onnx.load(src))); onnx.save(m, f"s_{lang}/fixed.onnx")
import collections; print(lang, len(m.graph.node), collections.Counter(n.op_type for n in m.graph.node), [(i.name, [d.dim_value for d in i.type.tensor_type.shape.dim]) for i in list(m.graph.input) + list(m.graph.output)])
tokens = [l.rstrip("\n").rsplit(" ", 1)[0] for l in open(tok, encoding="utf-8")]
o = ort.SessionOptions(); o.intra_op_num_threads = 3
a, b = ort.InferenceSession(src, o), ort.InferenceSession(f"s_{lang}/fixed.onnx", o); rows = []
for r in csv.reader(open(tsv, encoding="utf-8"), delimiter="\t", quoting=csv.QUOTE_NONE):
    f = os.path.join(wavs, r[1])
    if not os.path.exists(f): continue
    x, sr = sf.read(f, dtype="float32")
    if len(x) > 9.6 * sr: continue
    v = speech.features(x); n = v.shape[1]
    A = speech.letters(a.run(None, {a.get_inputs()[0].name: v[None], a.get_inputs()[1].name: np.array([n])})[0][0], tokens)
    p = np.zeros((1, 80, speech.FRAMES), np.float32); p[0, :, :n] = v; B = speech.letters(b.run(None, {b.get_inputs()[0].name: p, "keep": speech.keep(n)})[0][0], tokens)
    rows.append((speech.cer(r[3], A), speech.cer(r[3], B))); 
    if len(rows) <= 2: print(r[3], "|", A, "|", B)
    if len(rows) == 1: np.savez(f"s_{lang}/in.npz", x=p, keep=speech.keep(n), n=n); 
    if len(rows) >= 14: break
print("RESULT", lang, "recordings", len(rows), "wrong letters: original %.3f, fixed length %.3f" % tuple(np.mean(rows, 0)))
