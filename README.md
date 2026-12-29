<picture>
  <source media="(prefers-color-scheme: dark)" srcset="branding/logo-dark.svg">
  <img src="branding/logo-light.svg" alt="NuvoraOS" width="320">
</picture>

# NuvoraOS

A home-server operating system for the **Radxa ZERO 3E** (RK3566, ARM64) and for **ordinary PCs** (x86-64 with UEFI), with images for the [Raspberry Pi 4 and 5, the ROCK 5B and ARM machines with UEFI](docs/PORTING.md). It is Debian 12 without a desktop, with a web dashboard, one-click apps, and support for the board's video, NPU and GPU hardware and for graphics cards. Apps run directly under systemd. There is no emulation and no Android layer. Docker comes only with Home Assistant, whose own apps need it.

> **Status: not yet run on a real board or a real PC.** The images build and pass their tests: the board's system on ARM64 machines, the PC version in a virtual machine. The images for other boards are the least tested. Starting on the ZERO 3E, and all hardware acceleration, still need testing. See [STATUS](docs/STATUS.md).

## What it does

- **Apps:** 36 in the catalogue, including Jellyfin, Immich, Home Assistant, AdGuard Home, Samba, Vaultwarden and a local AI model. Each has its own account, memory limit and sandbox. All are off until you install them.
- **Smart speaker:** with a USB microphone and a speaker it answers questions and controls your home through Home Assistant. Speech recognition stays in the house.
- **Your own wake words:** type up to eight, in English, Hindi or Bengali, and teach them your voice.
- **An optional agent:** a model of your choice (the local one, or any service with the OpenAI or Anthropic protocol) that controls the home, searches the web, uses other tool servers (MCP) and follows your own commands. It is off until you turn it on; until then Home Assistant's own assistant answers.
- **Control of the hardware:** choose for each job whether the NPU, GPU, video engine or processor does it, and see what is really used. Clock speeds, kernel values, app limits and configuration files can be changed in the dashboard.
- **AI where you want it:** speech recognition, voices, own wake words, object detection and the language model can each run on this server, on another NuvoraOS or at a provider. This server takes over if the other one fails.
- **Sound:** USB and Bluetooth speakers (with a USB adapter), several at once and in step.
- **Cameras:** live view, and a message with a picture when a person or car appears.
- **Files and storage:** USB drives with partitions, folders on other computers (SMB, NFS, SFTP), shared folders, a file manager, backups and restore. Apps and media can move to another drive.
- **Memory:** a slider for the limit of each app, never above what the machine has, and optional encrypted disk memory on a drive.
- **Without a browser:** a text screen on HDMI and over the serial cable sets the server up and shows its state. A small OLED can show the address and the load.
- **People:** accounts with groups and permissions, passkeys, codes from an app, private files, and a sign-in in front of app pages.
- **Network:** firewall, port forwarding, dynamic DNS, Wake-on-LAN, Tailscale, Cloudflare Tunnel, and sites with HTTPS.
- **Mail:** your own mail server with a setup page for domain, mailboxes and DNS records.
- **Several servers:** manage them from one dashboard and move apps between them.
- **Your own containers:** an image, a `docker run` command or a Compose file becomes an app, without Docker.
- **Your own web apps:** deploy from Git or a ZIP file (Node, Python, Go, PHP, Bun, Deno or static).
- **Ten languages:** English, German, Portuguese, Spanish, Russian, Ukrainian, Arabic, Korean, and Simplified and Traditional Chinese.
- **Safe updates:** new versions come from this repository's releases. An update goes to a second system slot. If it does not start properly, the machine goes back by itself. Your data is never touched.

## Look at the dashboard first

You do not need the board for this. Install [Node.js](https://nodejs.org), then double-click `preview.cmd` on Windows, or run:

```sh
cd dashboard && npm ci && npm run demo
```

Open `http://localhost:5180`. It shows sample data, so nothing you change there is real.

## Install on a Radxa ZERO 3E

You need a ZERO 3E, a microSD card of 16 GB or more (32 GB or more if you want many apps), Ethernet and a second computer.

1. Compare the image's SHA-256 with `SHA256SUMS`.
2. Write `nuvoraos-*.img.xz` to the card with balenaEtcher or Raspberry Pi Imager ("Use custom", no extra settings). **This erases the card.**
3. Take the card out, put it back in, and open the drive called **NUVORA**. Paste your SSH public key into `authorized_keys.txt`. Name and network settings are in `nuvora.txt`.
4. Put the card in the board, then connect Ethernet and power. The first start takes a few minutes.
5. Open `http://nuvora.local`. It explains how to install the certificate of your server, then continues over HTTPS. The setup code is on the HDMI screen, in `setup-code.txt` on the NUVORA drive, or in `sudo cat /data/nuvora/state/setup-code` over SSH.

Or set it up without a browser: connect a monitor and a USB keyboard, or a serial cable (1,500,000 baud, 3.3 V), and follow the questions on the screen.

## Install on a PC

You need a 64-bit PC with UEFI (most since 2012), 4 GB of memory or more, network by cable, a USB stick of 16 GB or more, and a drive of 16 GB or more for the system.

1. Write `nuvoraos-*-pc-x86-64.img.xz` to the stick, as described above. **This erases the stick.**
2. Start the PC from the stick. The drives inside are not touched. Secure Boot can stay on.
3. Set the server up on its screen, or open `http://nuvora.local`.
4. Choose **Install on a drive** on the screen, or **Storage → Install on this machine** in the dashboard. **This erases the drive you choose, also another system such as Windows.** You have to type its name first. Your account and settings come along.
5. Switch off, take the stick out, and start again.

Do not connect two freshly written sticks to the same PC at once: they carry the same identity.

For an NVIDIA card (GeForce GTX 16, RTX 20 or newer), open **Performance → Graphics card**. Secure Boot has to be off for its driver.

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
