#!/bin/bash
# Converts the voices, the Hindi and Bengali recognition and the wake word model for the NPU of the RK3566.
# Runs on an x86-64 Linux machine with Python 3.11 and the packages of requirements.txt. Needs about 12 GB of disk.
#   NPU_WORK=/some/folder scripts/npu/convert.sh
# Every step ends with a RESULT line that compares Rockchip's simulator with the original model.
# The recordings for the comparison of the speech recognition (FLEURS, CC BY 4.0) go to $NPU_WORK/fleurs/{hi,bn},
# with their test.tsv; see README.md.
set -euo pipefail
: "${NPU_WORK:?a folder for downloads and results}"; export NPU_WORK OMP_NUM_THREADS="${OMP_NUM_THREADS:-3}"
H=$(cd "$(dirname "$0")" && pwd); W=$NPU_WORK; P=${PYTHON:-python3}
SO=https://github.com/k2-fsa/sherpa-onnx/releases/download
mkdir -p "$W"/{tts,speech,wake,w,out}
tarball() { [ -d "$3" ] || { mkdir -p "$3.part"; curl -sfL "$1" | tar xj --strip 1 -C "$3.part"; mv "$3.part" "$3"; }; echo "$2"; }
fetch() { # URL SHA256 FILE
  [ -f "$3" ] || curl -sfL --create-dirs -o "$3" "$1"
  echo "$2  $3" | sha256sum -c --quiet
}
only() { grep -E 'RESULT|Error' | cut -c1-400; }

for v in en_US-kristin en_US-ryan en_GB-cori en_GB-alan zh_CN-xiao_ya hi_IN-priyamvada hi_IN-pratham; do
  tarball "$SO/tts-models/vits-piper-$v-medium.tar.bz2" "$v" "$W/tts/${v#*-}"
  "$P" "$H/voice_all.py" "$W/tts/${v#*-}" "${v#*-}" 2>&1 | only
done
# Bengali has two of the sixteen speakers of one model: the best understood male and female ones.
B=$W/tts/bangla; U=https://huggingface.co/rhasspy/piper-voices/resolve/main/bn/bn_BD/google/medium
fetch "$U/bn_BD-google-medium.onnx" 825dd8c2315957e0287a14b9744eca1852a688bc369ae33cf8d005b28d9e4ab1 "$W/tts/bangla.onnx"
mkdir -p "$B"; cp "$W/tts/bangla.onnx" "$B/bn_BD-google-medium.onnx"
for f in bn_BD-google-medium.onnx.json MODEL_CARD; do [ -f "$B/$f" ] || curl -sfL -o "$B/$f" "$U/$f"; done
[ -d "$B/espeak-ng-data" ] || cp -r "$W/tts/pratham/espeak-ng-data" "$B/"
"$P" "$H/bengali.py" "$B" "$W/out/vits-piper-bn_BD-google-medium-int8"
"$P" "$H/voice_all.py" "$B" bangla_1 6 2>&1 | only
"$P" "$H/voice_all.py" "$B" bangla_2 12 2>&1 | only

# The same files as in applications/voice/app.toml
"$P" - "$H/../../applications/voice/app.toml" <<'Y' | while read -r url sum file; do fetch "$url" "$sum" "$W/speech/$file"; done
import sys, tomllib
for a in tomllib.load(open(sys.argv[1], "rb"))["archive"]:
    if a["dest"].startswith("indic/"): print(a["url"], a["sha256"], a["dest"][6:] + "/" + a["file"])
Y
cd "$W/w"
for l in hi bn; do
  "$P" "$H/speech_fixed.py" $l "$W/speech/$l/model.int8.onnx" "$W/speech/$l/tokens.txt" "$W/fleurs/$l/test.tsv" "$W/fleurs/$l" 2>&1 | only
  "$P" "$H/speech_convert.py" s_$l "$W/speech/$l/tokens.txt" 2>&1 | only
done
tarball "$SO/kws-models/sherpa-onnx-kws-zipformer-zh-en-3M-2025-12-20.tar.bz2" "wake words" "$W/wake/model"
"$P" "$H/wake.py" "$W/wake/model" "$W/w/wake" 2>&1 | only
"$P" "$H/bundle.py"
du -sh "$W"/out/*
