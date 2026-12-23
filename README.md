# NuvoraOS

A home-server operating system for one board, the **Radxa ZERO 3E** (RK3566, ARM64). It is Debian 12 without a desktop, with a web dashboard, one-click apps, and support for the board's video, NPU and GPU hardware. Apps run directly under systemd. There is no Docker, no emulation and no Android layer.

> **Status: not yet run on a real board.** The image builds and its system passes its tests on native ARM64 machines. Booting on the ZERO 3E, and all hardware acceleration, still need testing. See [STATUS](docs/STATUS.md).

## What it does

- **Apps:** 33 in the catalogue, including Jellyfin, Immich, Home Assistant, AdGuard Home, Samba, Vaultwarden and a local AI model. Each has its own account, memory limit and sandbox. All are off until you install them.
- **Files and storage:** USB drives, shared folders, a file manager, backups and restore.
- **Network:** firewall, port forwarding, dynamic DNS, Wake-on-LAN, Tailscale, Cloudflare Tunnel, and sites with HTTPS.
- **Your own web apps:** deploy from Git or a ZIP file (Node, Python, Go, PHP, Bun, Deno or static).
- **Safe updates:** a signed update goes to a second system slot. If it does not start properly, the board goes back by itself. Your data is never touched.

## Install

You need a ZERO 3E, a microSD card of 32 GB or more, Ethernet and a second computer.

1. Compare the image's SHA-256 with `SHA256SUMS`.
2. Write `nuvoraos-*.img.xz` to the card with balenaEtcher or Raspberry Pi Imager ("Use custom", no extra settings). **This erases the card.**
3. Take the card out, put it back in, and open the drive called **NUVORA**. Paste your SSH public key into `authorized_keys.txt`. Name and network settings are in `nuvora.txt`.
4. Put the card in the board, then connect Ethernet and power. The first start takes a few minutes.
5. Open `http://nuvora.local`. The setup code is in `setup-code.txt` on the NUVORA drive, or run `sudo cat /data/nuvora/state/setup-code` over SSH.

There is no default password. SSH accepts keys only, as user `admin`.

## Documents

| For | Read |
|---|---|
| Something does not work | [Troubleshooting and recovery](docs/TROUBLESHOOTING.md) |
| What is tested and what is not | [Status](docs/STATUS.md) |
| Building the image | [Building](docs/BUILDING.md) |
| How it is put together | [Architecture](docs/ARCHITECTURE.md), [Security](docs/SECURITY.md) |
| Video, NPU and GPU | [Acceleration](docs/ACCELERATION.md), [Hardware support](docs/HARDWARE_SUPPORT.md), [Benchmarks](docs/BENCHMARKS.md) |
| Compared with HomeDroid | [Feature audit](docs/HOMEDROID_FEATURE_AUDIT.md) |
| Working on the code | [AGENTS.md](AGENTS.md) |

## Licence

GPL-3.0. Large parts of the features and app recipes come from [HomeDroid](https://github.com/sudiptacmd/homedroid), also GPL-3.0. The image contains proprietary Rockchip parts; see [THIRD_PARTY.md](THIRD_PARTY.md) before you pass an image on.
