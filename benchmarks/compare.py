#!/usr/bin/env python3
"""Write docs/BENCHMARKS.md from benchmarks/results/*.json. A missing measurement stays "not measured"."""
import json, pathlib
here = pathlib.Path(__file__).resolve().parent
runs = {f.stem: json.loads(f.read_text()) for f in sorted((here / "results").glob("*.json"))}
ROWS = [("Boot time", "boot_time", ""), ("Memory used when idle", "idle.memory_mb", "MB"), ("Processor use when idle", "idle.cpu_percent", "%"), ("Processes", "idle.processes", ""),
    ("Installed packages", "idle.packages", ""), ("System size on the card", "idle.root_used_mb", "MB"), ("NuvoraOS services, memory", "idle.core_memory_mb", "MB"),
    ("Temperature when idle", "idle.temperature", "°C"), ("Temperature after a minute of full load", "load.temperature", "°C"), ("Clock speed under that load", "load.mhz", "MHz"),
    ("Sequential write", "storage.seq_write_mb_s", "MB/s"), ("Sequential read", "storage.seq_read_mb_s", "MB/s"), ("Random read, 4 KB", "storage.rand_read_iops", "IOPS"), ("Random write, 4 KB", "storage.rand_write_iops", "IOPS"),
    ("Network, sending", "network.send_mbit_s", "Mbit/s"), ("Network, receiving", "network.receive_mbit_s", "Mbit/s"),
    ("Processor, one core", "cpu.detail.million_steps_per_second.one_core", "M steps/s"), ("Processor, all cores", "cpu.detail.million_steps_per_second.all_cores", "M steps/s"), ("Memory copy", "cpu.detail.memory_copy_mb_s", "MB/s"),
    ("GPU test", "gpu.ok", ""), ("NPU test", "npu.ok", ""), ("Video test", "video.ok", ""),
    ("H.264 1080p encoding", "video.detail.H%264.encode_fps", "fps"), ("H.264 1080p decoding", "video.detail.H%264.decode_fps", "fps"), ("H.265 1080p encoding", "video.detail.H%265.encode_fps", "fps"), ("H.265 1080p decoding", "video.detail.H%265.decode_fps", "fps")]
def pick(d, path):
    for k in path.split("."):
        d = d.get(k.replace("%", ".")) if isinstance(d, dict) else None
    return {True: "pass", False: "fail"}.get(d, d) if isinstance(d, bool) else d
o = ["# Benchmarks", "", "<!-- Written by benchmarks/compare.py. Do not edit. -->", ""]
if not runs:
    o += ["**Nothing has been measured yet.** The board has not been reachable since the suite was written, so there are no numbers to show and none are estimated.", ""]
else:
    o += ["| Measurement | " + " | ".join(runs) + " |", "|---|" + "---|" * len(runs)]
    for name, path, unit in ROWS:
        v = [pick(r, path) for r in runs.values()]
        o.append(f"| {name} | " + " | ".join("not measured" if x is None else f"{x} {unit}".strip() for x in v) + " |")
    o += ["", *[f"- **{k}:** {r['os']}, kernel {r['kernel']}, measured {r['date']}" for k, r in runs.items()], ""]
o += ["## Method", "", "Run the same script on the same board, card and power supply, after ten idle minutes:", "", "```sh",
    "benchmarks/bench.sh A-official radxa@BOARD PC_ADDRESS    # official Radxa image", "benchmarks/bench.sh B-first    admin@BOARD PC_ADDRESS    # NuvoraOS as released",
    "benchmarks/bench.sh C-tuned    admin@BOARD PC_ADDRESS    # after a change", "```", "", "`PC_ADDRESS` is a computer on the same wired network running `iperf3 -s`. Without it, network speed is not measured.", "",
    "- **Kept changes:** a tuning change stays only if C beats B by more than the difference between two runs of B.", "- **Power:** the board has no power sensor. Measuring it needs a USB power meter.",
    "- **Jellyfin transcoding:** `tests/hardware/run.sh` runs it with Jellyfin's own ffmpeg.", ""]
(here.parent / "docs/BENCHMARKS.md").write_text("\n".join(o), encoding="utf-8", newline="\n")
