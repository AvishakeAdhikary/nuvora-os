# Status

Version 0.8.0. **It has not run on a ZERO 3E yet.** Software tests pass; everything that needs the board is UNVERIFIED. Version 1.0 waits for the board tests.

Labels: VERIFIED = passed on the board. CI-TESTED = passed on a native machine at GitHub: ARM64 for the board, x86-64 for a PC. PC-TESTED = passed in the x86-64 test copy. VM-TESTED = the real PC image passed in a virtual machine. UNVERIFIED = built, not tested where it matters. BLOCKED = cannot work yet.

A version is published only by a run in which all five images passed with every app; it is linked from the tag. Evidence for CI-TESTED: [run 52697357984](https://github.com/AvishakeAdhikary/nuvora-os/actions/runs/52697357984), commit 0bc5c32, 7,786 checks passed and none failed: 1,537 for the ZERO 3E image, 1,628 for the PC image, 1,555 for the Raspberry Pi image, 1,535 for the ROCK 5B image and 1,531 for ARM64 with UEFI. It covers all 38 apps, own containers, AI services on other machines, accounts and permissions, the encrypted connection, the sign-in in front of app pages, remote drives, the agent and the spoken questions. Everything meant for the NPU ran there on the processor; on the NPU it is UNVERIFIED. The image of 0.2.0 was built twice in [run 51616301004](https://github.com/AvishakeAdhikary/nuvora-os/actions/runs/51616301004), and both builds were identical bit for bit.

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
| 12 | AI on the NPU | UNVERIFIED | Object detection, speech recognition, voices and own wake words. The converted models give the right answers in Rockchip's simulator, and `nuvora-voice` works with a stand-in runtime. Language models use the processor: Rockchip's NPU language runtime does not support the RK3566 |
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
| Own wake words | CI-TESTED | `api.py wake-words`: said into a virtual microphone, with the built-in word off. On the ARM64 machine "Hey Nuvora" and "Shuno Bondhu" were both heard at the first try. How often they are heard: see below |
| Speech recognition, voices and own wake words on the NPU | UNVERIFIED | Fall back to the processor by themselves. Their speed on the board is unknown |

Speech recognition knows English, Hindi, Bengali, Chinese, Japanese, Korean and Cantonese. Answers are spoken in English, Hindi, Bengali or Chinese. Measured on 40 recordings of real people for each language (FLEURS, a PC): 14.8% wrong words in Hindi and 15.9% in Bengali, many of them other spellings. Home Assistant knows fewer kinds of commands in these two languages than in English.

**Own wake words, measured on a PC with computer voices, not people.** A word is learned from the built-in voices. The system then says it again, and learns from every version it did not recognise. Afterwards it heard 599 of 600 tries at the normal level with voices it knew, over five separate learnings. With voices it had never heard, only 113 of 150 were (75%): from 14 of 25 for "Shuno Bondhu" to 22 of 25 for "Hello kitchen". So teach every word you use with your own voice. Six words were learned three times, and 33 minutes of recorded speech were played against each result. They woke it up by mistake 4, 3 and 0 times, always as the Hindi greeting "नमस्ते घर". Expect about four mistakes in each hour of talking near it, fewer without that word. The level was chosen with the same recordings, which makes these figures a little kind. A real microphone and real people can give other results.

## Agent and control

| Part | State | Notes |
|---|---|---|
| Agent with the OpenAI and the Anthropic protocol | CI-TESTED | `api.py agent`, against stand-ins that check every request as the real services do. No real cloud model was used |
| Tools: Home Assistant, web search, web pages, other tool servers, server, notes | CI-TESTED | Same test, including the lock after reading a web page |
| Switch between the agent and Home Assistant's own assistant | CI-TESTED | Both ways, checked in Home Assistant's own settings |
| Choice of NPU, GPU, video engine or processor | CI-TESTED | The choice and the fallback with its reason. The NPU, GPU and video engine themselves are UNVERIFIED |
| Language models on the GPU | UNVERIFIED | May not work at all: Mesa's Vulkan driver for this GPU generation is unfinished |
| App limits, environment, configuration editor, kernel values | CI-TESTED | `api.py advanced` |
| Clock speeds | UNVERIFIED | Need the board |

## PC version

| Part | State | Notes |
|---|---|---|
| Start from a stick with Secure Boot on | VM-TESTED | `tests/image/vm.py`. No real PC has started it yet |
| Install on a drive, from the dashboard and from the text screen | VM-TESTED | Also what must be refused: the wrong word, the drive it runs from, drives that are too small |
| Update, going back, a kernel that does not load, a version that never gets ready | VM-TESTED | Same test |
| Disk memory when memory runs out | VM-TESTED | A program that needs more than the memory; its data comes back unchanged and the dashboard goes on answering |
| Apps | CI-TESTED | `all-apps.sh` with the PC image, in a container on an x86-64 machine at GitHub. Not on a real PC |
| NVIDIA driver | UNVERIFIED | The open module is built and fits the kernel, and the closed parts unpack. No machine with an NVIDIA card has run it |
| Language models and video on a graphics card | UNVERIFIED | Needs a real card. Speech, voices and object detection run on the processor |
| Network, sound and graphics hardware of real PCs | UNVERIFIED | |

## Other boards

| Image | State | Notes |
|---|---|---|
| `raspberry-pi`, `radxa-rock-5b`, `arm64-uefi` | UNVERIFIED on the machines | Built and checked as files. In a container on ARM64 servers, the tests of the dashboard, accounts, updates, drives and every app are CI-TESTED. No board has started them |
| Trial start and going back on a Raspberry Pi | CI-TESTED | `tests/image/slots.sh` plays the part of the Pi's firmware as its documentation describes it. The real firmware is UNVERIFIED |
| Orange Pi 5 and 5 Plus | UNVERIFIED | With `arm64-uefi` and the open UEFI firmware. An image of their own is BLOCKED: no kernel and loader as fixed files with checksums |
| Vicharak Axon | BLOCKED | No kernel or loader that can be pinned and passed on |

See [PORTING](PORTING.md) for what works on which board.

## People and security

| Part | State | Notes |
|---|---|---|
| Groups and permissions | CI-TESTED | Rust tests try each group against every address |
| HTTPS with an own certificate | CI-TESTED | `api.py basic` checks it on both ports. Installing it was not tried on real phones |
| Passkeys | PC-TESTED | With the virtual passkey of a browser. No real phone or security key was used |
| Codes from an app, backup codes | CI-TESTED | Against the examples of the standard; replayed codes are refused |
| Private files, SSH, terminal for each person | CI-TESTED | `api.py people` |
| Sign-in in front of app pages | CI-TESTED | `api.py gate` |
| Sign-in messages, limits, log that shows changes | CI-TESTED | `api.py hardening` |
| Outside security review | Not done | |

## AI on other machines, own containers

| Part | State | Notes |
|---|---|---|
| Speech recognition, voices, own wake words, object detection elsewhere | CI-TESTED | `api.py elsewhere`, against stand-ins for each protocol, also with the other side switched off in the middle. No real provider was used |
| Home Assistant's tools, prompts and documents for the agent | CI-TESTED | `api.py agent` |
| Own containers | CI-TESTED | `api.py own` with nginx, PostgreSQL and BusyBox |
| Threads | PC-TESTED | `tests/threads.sh` (loom and ThreadSanitizer) and `api.py load` |

## Drives, memory and screens

| Part | State | Notes |
|---|---|---|
| Growing to the whole card | CI-TESTED | `tests/image/grow.sh` on loop disks. UNVERIFIED on a real card |
| Partitions, drives after a restart, moving apps and media | CI-TESTED | `tests/image/drives.sh` on a virtual removable drive, also with the drive pulled out and moves cut off in the middle |
| Disk memory | PC-TESTED | Set up, used and taken away in `drives.sh`. Under real memory pressure it was tested in a virtual PC, not on a memory card |
| Memory and processor limits | CI-TESTED | `api.py advanced`: more than the machine has is refused by the server, not only by the slider |
| Remote drives: SMB, NFS, SFTP | CI-TESTED | `tests/image/remote.sh` against real servers that vanish and change their identity; SFTP also inside the system (`api.py machine`). No NAS product was used |
| Text console and guided setup | CI-TESTED | `tests/console/run.py` on a pseudo terminal, and a complete setup of a real system on a PC. UNVERIFIED on HDMI and on the board's serial line |
| Small display | UNVERIFIED | Its pages are compared with stored pictures. No display has been connected |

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
