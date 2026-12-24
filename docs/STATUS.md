# Status

Version 0.1.0. **It has not run on a ZERO 3E yet.** Software tests pass; everything that needs the board is UNVERIFIED. Version 1.0 waits for the board tests.

Labels: VERIFIED = passed on the board. CI-TESTED = passed on a native ARM64 machine. PC-TESTED = passed in the x86-64 test copy. UNVERIFIED = built, not tested where it matters. BLOCKED = cannot work yet.

Evidence for CI-TESTED: [run 51474902535](https://github.com/AvishakeAdhikary/nuvora-os/actions/runs/51474902535), commit `64d6551`, 750 checks, none failed. It covers 32 of the 33 apps; object detection needs the board's NPU. Two builds were identical bit for bit.

## Milestones

| # | Milestone | State | Open |
|---|---|---|---|
| 1 | Audit | Done | |
| 2 | Bootable image | Built, UNVERIFIED | First start, Ethernet, USB, temperatures, three restarts |
| 3 | Acceleration | Built, UNVERIFIED | All of `nuvora-diag` on the board |
| 4 | Core | CI-TESTED | The same tests on the board |
| 5 | Dashboard | PC-TESTED | Real sensor values |
| 6 | Applications | CI-TESTED | Object detection, hardware video, memory use on the board |
| 7 | Optimization | Not started | Needs measurements A, B and C on the board. Tools are ready |
| 8 | Release | Partly done | Update and rollback on the board; an outside security review |

## Definition of done

| # | Requirement | State | Evidence or what is missing |
|---|---|---|---|
| 1 | Starts its own Linux system | UNVERIFIED | Bootloader files match Radxa's image byte for byte; partitions, kernel and boot files are checked by `tests/image/verify.sh`. It has not been started on the board |
| 2 | Official ZERO 3E hardware configuration | UNVERIFIED | Radxa's kernel 6.1.84-10, device tree and bootloader |
| 3 | All services native ARM64 | CI-TESTED | `verify.sh` looks for programs of other processor types |
| 4 | No Android or PRoot | CI-TESTED | `verify.sh` |
| 5 | No mandatory containers or emulation | CI-TESTED | Apps run under systemd. Some come from container images that are unpacked and run directly |
| 6 | Web dashboard | PC-TESTED | `tests/dashboard/flows.mjs`; the API is CI-TESTED |
| 7 | Native hardware monitoring | UNVERIFIED | Reads the kernel directly. Missing sensors show as unavailable |
| 8 | Storage and network management | CI-TESTED | `tests/container/api.py`, `tests/image/drives.sh`. Real USB drives and changing the board's address are UNVERIFIED |
| 9 | Applicable HomeDroid features | Partly done | See [the feature audit](HOMEDROID_FEATURE_AUDIT.md) and the gaps below |
| 10 | Hardware acceleration | UNVERIFIED | `nuvora-diag` |
| 11 | Jellyfin with hardware video | UNVERIFIED | Jellyfin works; its hardware path needs the board |
| 12 | AI on the NPU | UNVERIFIED | Object detection app. Language models use the processor: Rockchip's NPU language runtime does not support the RK3566 |
| 13 | Safe updates | CI-TESTED | `tests/image/slots.sh`: unsigned, altered and older updates are refused |
| 14 | Recovers from a failed update | CI-TESTED | `slots.sh`: goes back by itself after a forced failure. UNVERIFIED on the board |
| 15 | Reproducible build instructions | CI-TESTED | [BUILDING](BUILDING.md); `tests/image/same.sh` found two builds identical |
| 16 | Flashable image | UNVERIFIED | The image is made and checked. Nobody has flashed it |

## HomeDroid features that are missing or smaller

- **Mail setup wizard:** use Stalwart's own setup page.
- **Languages:** English only.
- **Several devices:** the dashboard shows other NuvoraOS machines but does not manage them or move apps between them.
- **Dashboard layouts, widgets and themes:** one fixed design.
- **Cameras:** network cameras can be viewed. No motion clips or announcements.
- **Routines:** feeds and server health, no mail source and no speech.
- **Secrets:** readable by root only, not encrypted.
- **Logs:** limited in size, no memory-only option.
- **Tailscale Funnel:** not offered. Use Cloudflare Tunnel for public access.
- **FlareSolverr (BLOCKED):** needs a full Chromium. Use indexers that do not need it.

Phone-only features (battery, infrared, touch deck and so on) do not apply to this board.

## Not tested at all

Public HTTPS certificates, dynamic DNS, Tailscale and Cloudflare sign-in, cloud AI providers, real cameras, USB radios for Home Assistant. They need accounts or hardware.

## Test on the board

**Before replacing the official system**, measure it once, so there is something to compare with:

```sh
benchmarks/bench.sh A-official radxa@<address>
```

After flashing (see the [README](../README.md#install)):

```sh
tests/hardware/run.sh admin@nuvora.local --reboots
benchmarks/bench.sh B-first admin@nuvora.local
```

Results go to `tests/hardware/results/` and `benchmarks/results/`. Change a label here only with such a result.
