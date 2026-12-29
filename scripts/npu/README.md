# Models for the NPU

NuvoraOS runs speech recognition, voices and wake words on the RK3566's NPU. English, Chinese, Japanese, Korean and Cantonese recognition comes ready-made from the sherpa-onnx project. The other models did not exist for this NPU, so these scripts make them from the published originals.

| Script | What it does |
|---|---|
| `convert.sh` | Downloads the originals and runs everything below |
| `voice.py`, `voice_convert.py`, `voice_all.py` | Split a Piper voice: the text part stays on the processor, the sound part goes to the NPU |
| `speech.py`, `speech_fixed.py`, `speech_convert.py` | Hindi and Bengali recognition with a fixed length of 10 seconds |
| `wake.py` | The wake word model |
| `bengali.py` | The Bengali voice in the form sherpa-onnx wants |
| `bundle.py` | Collects the results, each with an input and the answer of the original model |

`nuvora-voice` runs each stored check on the board before it uses the NPU for a job. If the answer differs too much, the processor does the job and the dashboard shows the reason.

## Three limits of this NPU that shaped the models

- **At most 8,191 values in a row.** The last stage of a voice produces far longer rows, so it works on ten overlapping tiles.
- **16-bit floats.** Written-out layer normalisation squares its values, which overflows. The scripts replace it with the single operation that the NPU has for it.
- **Fixed shapes.** Short recordings are padded. A second input tells the speech recognition which steps are real, so that it does not listen to the padding.

## Results in Rockchip's simulator

These compare the converted model with its original. **They are not measurements on a board.**

| Model | Result |
|---|---|
| Nine voices | 30.5 to 48.9 dB above the difference |
| Hindi and Bengali recognition | Same share of wrong letters as the original on FLEURS recordings |
| Wake words | Same choice in 112 of 112 steps |

## Running it

```sh
python3.11 -m venv /srv/npu/v && /srv/npu/v/bin/pip install -r scripts/npu/requirements.txt
NPU_WORK=/srv/npu PYTHON=/srv/npu/v/bin/python scripts/npu/convert.sh
```

The recordings come from [FLEURS](https://huggingface.co/datasets/google/fleurs) (CC BY 4.0): put the test recordings and `test.tsv` of `hi_in` and `bn_in` into `$NPU_WORK/fleurs/hi` and `$NPU_WORK/fleurs/bn`.
Licences of the models are in [THIRD_PARTY.md](../../THIRD_PARTY.md).
