# Benchmarks

<!-- Written by benchmarks/compare.py. Do not edit. -->

**Nothing has been measured yet.** The board has not been reachable since the suite was written, so there are no numbers to show and none are estimated.

## Method

Run the same script on the same board, card and power supply, after ten idle minutes:

```sh
benchmarks/bench.sh A-official radxa@BOARD PC_ADDRESS    # official Radxa image
benchmarks/bench.sh B-first    admin@BOARD PC_ADDRESS    # NuvoraOS as released
benchmarks/bench.sh C-tuned    admin@BOARD PC_ADDRESS    # after a change
```

`PC_ADDRESS` is a computer on the same wired network running `iperf3 -s`. Without it, network speed is not measured.

- **Kept changes:** a tuning change stays only if C beats B by more than the difference between two runs of B.
- **Power:** the board has no power sensor. Measuring it needs a USB power meter.
- **Jellyfin transcoding:** `tests/hardware/run.sh` runs it with Jellyfin's own ffmpeg.
