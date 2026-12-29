# Third-party parts

NuvoraOS itself is GPL-3.0. This lists what it contains or downloads.

## Read this before you pass an image on

These parts are **not open source**. This repository contains none of them, only the addresses they are downloaded from.

| Part | Where | Terms |
|---|---|---|
| RKNN runtime (`librknnrt.so`) | Not in the image. The apps Object detection and Voice assistant download it from Rockchip | [RKNN SDK licence](https://github.com/airockchip/rknn-toolkit2/blob/master/LICENSE). It does not clearly allow passing the file on, so do not add it to an image |
| First bootloader stage and trusted firmware | In the image | Rockchip binaries. [Their licence](https://github.com/rockchip-linux/rkbin/blob/master/LICENSE) allows copying and distributing them |
| Raspberry Pi start firmware (`raspi-firmware`: `start4.elf`, `fixup4.dat`) | In the Raspberry Pi image | [Broadcom's licence](https://github.com/raspberrypi/firmware/blob/master/boot/LICENCE.broadcom): may be passed on unchanged, for use with a Raspberry Pi only. The text lies beside the files |
| NVIDIA driver 620.73.04: libraries and GSP firmware | Not in the image. A PC downloads it from NVIDIA when you switch the driver on | [NVIDIA driver licence](https://www.nvidia.com/en-us/drivers/nvidia-license/linux/). You accept it in the dashboard |
| Firmware for network, graphics and processors | In the images for UEFI machines, from Debian's `non-free-firmware`: `firmware-misc-nonfree`, `firmware-realtek`, `firmware-iwlwifi`, `firmware-atheros`, `firmware-bnx2`, `firmware-amd-graphics`, `intel-microcode`, `amd64-microcode` | Each maker's own terms, which allow passing the files on unchanged. They are in `/usr/share/doc/<package>/copyright` |
| YOLOv8 model weights | In the image | AGPL-3.0, from Ultralytics through Rockchip's model zoo |

## In the images for Radxa boards, from Radxa and Rockchip

Pinned by SHA-256 in the `vendor.lock` of each board. `rknn-model-zoo` is only on the ZERO 3E. Radxa deletes older packages from its server, so the ones under open licences are kept in the release [build-files](https://github.com/AvishakeAdhikary/nuvora-os/releases/tag/build-files) of this repository.

| Package | Version | Licence |
|---|---|---|
| linux-image | 6.1.84-10 | GPL-2.0 |
| linux-headers | 6.1.84-10 | GPL-2.0 |
| u-boot | 2017.09-51 | GPL-2.0+Rockchip-blobs |
| radxa-overlays | 0.1.27 | GPL-2.0 |
| librga2 | 2.2.0-1 | Apache-2.0 |
| librockchip-mpp1 | 1.5.0-1 | Apache-2.0 |
| librockchip-vpu0 | 1.5.0-1 | Apache-2.0 |
| rockchip-mpp-demos | 1.5.0-1 | Apache-2.0 |
| rockchip-udev | 0.4.2-5 | GPL-2.0 |
| radxa-udev | 0.1.4 | GPL-3.0 |
| rknn-model-zoo | 1.6.0-1 | GPL-3.0+AGPL-3.0-weights |

## In the image for the Raspberry Pi

| Package | Version | Licence |
|---|---|---|
| linux-image | 6.12.119-1+rpt1 | GPL-2.0. Source: package `linux` of the same version at [archive.raspberrypi.com](https://archive.raspberrypi.com/debian/pool/main/l/linux/) and [github.com/raspberrypi/linux](https://github.com/raspberrypi/linux) |
| raspi-firmware | 1.20260915-1 | Broadcom, see above |

## In the PC image

| Part | Version | Licence |
|---|---|---|
| [NVIDIA open kernel modules](https://github.com/NVIDIA/open-gpu-kernel-modules) | 620.73.04 | MIT and GPL-2.0. Built by `build/nvidia.sh`, source pinned in `board/pc-x86-64/board.env` |
| Linux, shim and GRUB | Debian's signed packages | GPL-2.0, BSD-2-Clause, GPL-3.0 |

All other system packages are Debian 12. Their licences are in `/usr/share/doc/*/copyright` on the server, and `packages.txt` beside each image lists the exact versions.

## Models converted for this project

The release [build-files](https://github.com/AvishakeAdhikary/nuvora-os/releases/tag/build-files) also holds these models, changed for the NPU by [scripts/npu](scripts/npu/README.md). They keep the licences of their originals, which are inside the files.

| File | Made from | Licence |
|---|---|---|
| `voice-npu-rk3566-1.tar.xz` | Piper voices and the sherpa-onnx wake word model `zipformer-zh-en-3M` | Each voice has its own, in `licences/`. The Hindi voices are CC BY-NC-SA 4.0, not for commercial use. Wake word model: Apache-2.0 |
| `indic-npu-rk3566-1.tar.xz` | AI4Bharat IndicConformer, Hindi and Bengali | MIT |
| `vits-piper-bn_BD-google-medium-int8.tar.xz` | Piper voice `bn_BD-google-medium` (OpenSLR 37, Google) | CC BY-SA 4.0 |

## Reused work

| Work | Licence | Used for |
|---|---|---|
| HomeDroid 2.0.2 and 2.1.1, commits `8098b38` and `9a5e609` | GPL-3.0 | App recipes, resource estimates, media linking, validation rules, assistant tools |
| design-language by Avishake Adhikary | CC BY 4.0 | Dashboard colours, type and layout |
| Vue, Vue Router, Vite, xterm.js | MIT | Dashboard |
| Lucide icons | ISC | Dashboard |
| Inter, JetBrains Mono | OFL-1.1 | Dashboard fonts, served from the board |
| embedded-graphics, embedded-graphics' built-in fonts | MIT or Apache-2.0; fonts public domain | Small display |
| ratatui, crossterm, tungstenite | MIT; MIT; MIT or Apache-2.0 | Text console |
| [saphyr-parser](https://github.com/saphyr-rs/saphyr) | MIT or Apache-2.0 | Reading Compose files |
| [Moby](https://github.com/moby/profiles) list of allowed system calls, commit `9ee3204` | Apache-2.0 | Own containers. Made into `rootfs/usr/share/nuvora/seccomp.json` by `scripts/seccomp.py` |
| Rust crates | See `core/Cargo.lock`; mostly MIT or Apache-2.0 | Core |
| [webauthn-rs](https://github.com/kanidm/webauthn-rs) | MPL-2.0 | Passkeys. Used unchanged |

## Downloaded only when you install the app

Nothing here is in the image, except apps marked "in the image".

| App | Version | Licence | Source |
|---|---|---|---|
| AdGuard Home | 1.0.3 | GPL-3.0 | adguard.com/adguard-home/overview.html |
| aria2 | debian12 | GPL-2.0 | aria2.github.io (in the image) |
| Audiobookshelf | 2.38.0 | GPL-3.0 | www.audiobookshelf.org |
| BrightBean Studio | 14b92fc | AGPL-3.0 | github.com/brightbeanxyz/brightbean-studio |
| Caddy | 2.11.9 | Apache-2.0 | caddyserver.com |
| Cloudflare Tunnel | 2026.12.2 | Apache-2.0 | github.com/cloudflare/cloudflared |
| filex | 0.64.0 | AGPL-3.0 | github.com/BRF-Tech/filex |
| Fireshare | 1.9.8 | GPL-3.0 | github.com/ShaneIsrael/fireshare |
| Cameras | 1.11.0-2 | MIT; FFmpeg GPL-3.0 | github.com/AlexxIT/go2rtc, github.com/jellyfin/jellyfin-ffmpeg |
| FlareSolverr | 3.5.2 | MIT; Chromium BSD-3-Clause | github.com/FlareSolverr/FlareSolverr |
| HolyArrs | 1.4.22 | AGPL-3.0 | github.com/HolyArrs/HolyArrs |
| Home Assistant | supervised-1 (updates itself) | Apache-2.0; Docker Engine Apache-2.0 | www.home-assistant.io, download.docker.com |
| Immich | 3.2.4 | AGPL-3.0 | immich.app |
| Jellyfin | 12.4 | GPL-2.0 | jellyfin.org |
| Local AI | 2026.12-2 | MIT; contains Mesa, MIT | github.com/ggml-org/llama.cpp |
| Minecraft (Paper) | 26.3-273 | GPL-3.0; Minecraft server proprietary | papermc.io |
| Mosquitto | debian12 | EPL-2.0 | mosquitto.org (in the image) |
| n8n | 3.4.5 | Sustainable Use License (not open source) | n8n.io |
| Navidrome | 0.66.0 | GPL-3.0; FFmpeg GPL-3.0 | github.com/navidrome/navidrome, github.com/jellyfin/jellyfin-ffmpeg |
| NFS server | debian12 | GPL-2.0 | linux-nfs.org (in the image) |
| Node-RED | 5.0.10 | Apache-2.0 | nodered.org |
| Object detection | 4 | GPL-3.0; YOLOv8 model AGPL-3.0; RKNN runtime proprietary | github.com/airockchip/rknn_model_zoo (in the image) |
| opencode | 2.6.7 | MIT | opencode.ai |
| OpenTubeX Sync | 2026.12 | AGPL-3.0 | github.com/opentubex/sync-server |
| Private web search | 2026.12.29 | AGPL-3.0 | github.com/searxng/searxng |
| Prowlarr | 3.2.1.5871 | GPL-3.0 | prowlarr.com |
| qBittorrent | debian12 | GPL-2.0 | www.qbittorrent.org (in the image) |
| Radarr | 7.1.2.11103 | GPL-3.0 | radarr.video |
| RomM | 5.5.2 | AGPL-3.0 | romm.app |
| Samba | debian12 | GPL-3.0 | www.samba.org (in the image) |
| Jellyseerr | 3.5.2 | MIT | github.com/seerr-team/seerr |
| Sonarr | 4.0.20.3014 | GPL-3.0 | sonarr.tv |
| Stalwart Mail | 1.3.2 | AGPL-3.0 | stalw.art |
| Syncthing | debian12 | MPL-2.0 | syncthing.net (in the image) |
| Tailscale | 1.106.6 | BSD-3-Clause | tailscale.com |
| Vaultwarden | 1.38.0 | AGPL-3.0 | github.com/dani-garcia/vaultwarden |
| Voice assistant | 4 | Apache-2.0 and GPL-3.0 (Piper voices, sherpa-onnx); wake word model Apache-2.0; SenseVoice model: FunASR model licence, not open source; Hindi and Bengali recognition: AI4Bharat IndicConformer, MIT; Hindi voices CC BY-NC-SA 4.0, not for commercial use; Bengali voice CC BY-SA 4.0; RKNN runtime proprietary | huggingface.co/ai4bharat, github.com/k2-fsa/sherpa-onnx, github.com/OHF-Voice/linux-voice-assistant |
| YTPTube | 2026.12 | MIT | github.com/arabcoders/ytptube |
