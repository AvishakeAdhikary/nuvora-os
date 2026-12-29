# Status

Version 0.2.2. **It has not run on a ZERO 3E yet.** Software tests pass; everything that needs the board is UNVERIFIED. Version 1.0 waits for the board tests.

Labels: VERIFIED = passed on the board. CI-TESTED = passed on a native ARM64 machine. PC-TESTED = passed in the x86-64 test copy. UNVERIFIED = built, not tested where it matters. BLOCKED = cannot work yet.

Evidence for CI-TESTED: [run 52409691309](https://github.com/AvishakeAdhikary/nuvora-os/actions/runs/52409691309), commit 2954a49, 978 checks passed and none failed. It covers all 35 apps. Object detection and speech recognition ran there on the processor; on the NPU they are UNVERIFIED. The image of 0.2.0 was built twice in [run 51616301004](https://github.com/AvishakeAdhikary/nuvora-os/actions/runs/51616301004), and both builds were identical bit for bit.

## Milestones

| # | Milestone | State | Open |
|---|---|---|---|
| 1 | Audit | Done | |
| 2 | Bootable image | Built, UNVERIFIED | First start, Ethernet, USB, temperatures, three restarts |
| 3 | Acceleration | Built, UNVERIFIED | All of `nuvora-diag` on the board |
| 4 | Core | CI-TESTED | The same tests on the board |
| 5 | Dashboard | PC-TESTED | Real sensor values |
| 6 | Applications | CI-TESTED | NPU, hardware video, sound devices and memory use on the board |
| 7 | Optimization | Not started | Needs measurements A, B and C on the board. Tools are ready |
| 8 | Release | Partly done | Update and rollback on the board; an outside security review |

## Definition of done

| # | Requirement | State | Evidence or what is missing |
|---|---|---|---|
| 1 | Starts its own Linux system | UNVERIFIED | Bootloader files match Radxa's image byte for byte; partitions, kernel and boot files are checked by `tests/image/verify.sh`. It has not been started on the board |
| 2 | Official ZERO 3E hardware configuration | UNVERIFIED | Radxa's kernel 6.1.84-10, device tree and bootloader |
| 3 | All services native ARM64 | CI-TESTED | `verify.sh` looks for programs of other processor types |
| 4 | No Android or PRoot | CI-TESTED | `verify.sh` |
| 5 | No mandatory containers or emulation | CI-TESTED | Apps run under systemd. Some come from container images that are unpacked and run directly. Home Assistant is the exception: its own apps are containers, so it brings Docker, which leaves with it |
| 6 | Web dashboard | PC-TESTED | `tests/dashboard/flows.mjs`; the API is CI-TESTED |
| 7 | Native hardware monitoring | UNVERIFIED | Reads the kernel directly. Missing sensors show as unavailable |
| 8 | Storage and network management | CI-TESTED | `tests/container/api.py`, `tests/image/drives.sh`. Real USB drives and changing the board's address are UNVERIFIED |
| 9 | Applicable HomeDroid features | CI-TESTED | See [the feature audit](HOMEDROID_FEATURE_AUDIT.md) and the limits below |
| 10 | Hardware acceleration | UNVERIFIED | `nuvora-diag` |
| 11 | Jellyfin with hardware video | UNVERIFIED | Jellyfin works; its hardware path needs the board |
| 12 | AI on the NPU | UNVERIFIED | Object detection and speech recognition. Language models use the processor: Rockchip's NPU language runtime does not support the RK3566 |
| 13 | Safe updates | CI-TESTED | `tests/image/slots.sh`: unreleased, altered and older updates are refused; a private repository, a broken download |
| 14 | Recovers from a failed update | CI-TESTED | `slots.sh`: goes back by itself after a forced failure. UNVERIFIED on the board |
| 15 | Reproducible build instructions | CI-TESTED | [BUILDING](BUILDING.md); `tests/image/same.sh` found two builds identical |
| 16 | Flashable image | UNVERIFIED | The image is made and checked. Nobody has flashed it |

## Smart speaker

| Part | State | Notes |
|---|---|---|
| Home Assistant with its Supervisor and app store | CI-TESTED | An app was installed from the store and started. Its warning about systems other than its own is hidden, because its apps work here. It reports itself healthy |
| Wake word, question, spoken answer | CI-TESTED | "What time is it?" was played into a virtual microphone and the answer was heard, also in Hindi and Bengali. No real microphone was used |
| Several speakers in step | CI-TESTED | Two virtual speakers in a group, 0.00 ms apart. Real Bluetooth speakers add their own delay, which the Sound page can correct |
| Bluetooth pairing | UNVERIFIED | Needs a USB Bluetooth adapter: the ZERO 3E has no radio |
| Speech recognition on the NPU | UNVERIFIED | Falls back to the processor by itself. Its speed on the board is unknown |

Speech recognition knows English, Hindi, Bengali, Chinese, Japanese, Korean and Cantonese. Answers are spoken in English, Hindi, Bengali or Chinese. Measured on 40 recordings of real people for each language (FLEURS, a PC): 14.8% wrong words in Hindi and 15.9% in Bengali, many of them other spellings. Home Assistant knows fewer kinds of commands in these two languages than in English. Hindi and Bengali recognition runs on the processor, not on the NPU.

## Known limits

- **USB cameras** save pictures, not films.
- **Encrypted passwords** protect a lost card, not a lost board with its card. See [SECURITY](SECURITY.md).
- **FlareSolverr** starts a whole browser for each request and cannot pass every check.
- **Translations** have not been reviewed by native speakers. Less common error messages are English.

Phone-only features do not apply to this board: battery, infrared, touch deck, the phone's own camera and screen, and the Wi-Fi repeater.

## Not tested at all

Public HTTPS certificates, mail to and from the internet, dynamic DNS, Tailscale and Cloudflare sign-in, Telegram, Discord, cloud AI providers, real cameras, microphones and speakers, USB radios for Home Assistant. They need accounts or hardware.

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
