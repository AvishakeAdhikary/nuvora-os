<picture>
  <source media="(prefers-color-scheme: dark)" srcset="branding/logo-dark.svg">
  <img src="branding/logo-light.svg" alt="NuvoraOS" width="320">
</picture>

# NuvoraOS

**A home server that you control from the browser.** Apps, files, smart home, voice and AI on a board the size of a stick of gum, or on an old PC. Debian 12 underneath, no desktop, and no Docker unless Home Assistant needs it.

[Download](https://github.com/AvishakeAdhikary/nuvora-os/releases/latest) · [Try the dashboard](#try-the-dashboard-first) · [Install](#install) · [Changelog](CHANGELOG.md) · [What is tested](docs/STATUS.md)

[![Moving extract from the trailer: the board draws itself, apps fly in, speakers play in step. Click to play the whole film](docs/media/trailer.webp)](docs/media/trailer.mp4)

**[Play the trailer](docs/media/trailer.mp4)**, 3:52 with sound, or get it in [1080p at 60 frames per second](https://github.com/AvishakeAdhikary/nuvora-os/releases/download/v0.8.0/nuvoraos-trailer-1080p60.mp4).

> [!WARNING]
> **It has not run on a real board or a real PC yet.** The images build and pass their tests on servers and in a virtual machine. Starting on the hardware, and everything that needs the NPU, GPU or video engine, is still untested. [STATUS](docs/STATUS.md) lists it part by part.

## Which image

| Your machine | File |
|---|---|
| **Radxa ZERO 3E** (the main target) | `nuvoraos-*-radxa-zero-3e.img.xz` |
| PC, 64-bit with UEFI | `nuvoraos-*-pc-x86-64.img.xz` |
| Raspberry Pi 4, 400, 5, 500, Compute Module 4 and 5 | `nuvoraos-*-raspberry-pi.img.xz` |
| Radxa ROCK 5B | `nuvoraos-*-radxa-rock-5b.img.xz` |
| ARM server or board with UEFI | `nuvoraos-*-arm64-uefi.img.xz` |

The last three are the least tested. [Other boards](docs/PORTING.md) says what works on which one, and how to add yours.

## What it does

![The overview page with sample data](docs/media/overview.webp)

| | |
|---|---|
| ![Applications](docs/media/apps.webp) | ![Home automation](docs/media/home.webp) |
| ![Storage](docs/media/storage.webp) | ![Performance](docs/media/performance.webp) |

*All pictures show sample data.*

**Apps.** 38 in the catalogue, such as Jellyfin, Immich, Home Assistant, AdGuard Home, Samba and Vaultwarden. Each has its own account, memory limit and sandbox, and is off until you install it. Paste a `docker run` command or a Compose file for your own containers, or deploy a web app from Git or a ZIP file.

**Smart home and voice.** With a microphone and a speaker it answers questions and controls your home through Home Assistant. Speech stays in the house. You can type your own wake words in English, Hindi or Bengali, play on several Bluetooth or USB speakers in step, and get a message with a picture when a camera sees a person or a car.

**AI where you want it.** The language model, speech recognition, voices, wake words and object detection can each run on this server, on another NuvoraOS or at a provider. An optional agent controls the home, searches the web and uses tool servers (MCP). It is off until you turn it on.

**Files and drives.** USB drives, network folders from other computers (SMB, NFS, SFTP), shared folders, a file manager and backups. Apps and media can move to another drive.

**People and security.** Accounts with groups and permissions, passkeys, codes from an app, private files, HTTPS with an own certificate, and a sign-in in front of app pages.

**Network.** Firewall, port forwarding, dynamic DNS, Wake-on-LAN, Tailscale, Cloudflare Tunnel, own sites with HTTPS, and a mail server. Several servers can be managed from one dashboard.

**Control.** Sliders for the memory and processor of each app, encrypted disk memory, clock speeds, and the choice between NPU, GPU and processor for each job.

**Without a browser.** A text screen on HDMI or a serial cable sets the server up. A small OLED can show its address and load.

**Updates that go back by themselves.** A new version goes to a second system slot. If it does not start, the machine returns to the one before. Your data is not touched.

The dashboard speaks ten languages: English, German, Portuguese, Spanish, Russian, Ukrainian, Arabic, Korean, Simplified and Traditional Chinese.

## Try the dashboard first

No board needed. Install [Node.js](https://nodejs.org), then double-click `preview.cmd` on Windows, or run:

```sh
cd dashboard && npm ci && npm run demo
```

Open `http://localhost:5180`. It shows sample data, so nothing you change there is real.

## Install

### On a Radxa ZERO 3E or another board

You need a microSD card of 16 GB or more (32 GB or more if you want many apps), Ethernet and a second computer.

1. Compare the SHA-256 of the image with `SHA256SUMS`.
2. Write the `.img.xz` file to the card with balenaEtcher or Raspberry Pi Imager ("Use custom", no extra settings). **This erases the card.**
3. Take the card out, put it back in, and open the drive called **NUVORA**. Paste your SSH public key into `authorized_keys.txt`. Name and network settings are in `nuvora.txt`.
4. Put the card in the board, then connect Ethernet and power. The first start takes a few minutes.
5. Open `http://nuvora.local`. It explains how to install the certificate of your server, then continues over HTTPS. The setup code is on the HDMI screen, in `setup-code.txt` on the NUVORA drive, or in `sudo cat /data/nuvora/state/setup-code` over SSH.

Or set it up without a browser: connect a monitor and a USB keyboard, or a serial cable (1,500,000 baud on the ZERO 3E, 3.3 V), and follow the questions on the screen.

A Raspberry Pi and an ARM machine with UEFI need a few more steps. They are in [Other boards](docs/PORTING.md).

### On a PC

You need a 64-bit PC with UEFI (most since 2012), 4 GB of memory or more, network by cable, a USB stick of 16 GB or more, and a drive of 16 GB or more for the system.

1. Write the image to the stick, as described above. **This erases the stick.**
2. Start the PC from the stick. The drives inside are not touched. Secure Boot can stay on.
3. Set the server up on its screen, or open `http://nuvora.local`.
4. Choose **Install on a drive** on the screen, or **Storage → Install on this machine** in the dashboard. **This erases the drive you choose, also another system such as Windows.** You have to type its name first. Your account and settings come along.
5. Switch off, take the stick out, and start again.

Do not connect two freshly written sticks to the same PC at once: they carry the same identity.

For an NVIDIA card (GeForce GTX 16, RTX 20 or newer), open **Performance → Graphics card**. Secure Boot has to be off for its driver.

There is no default password. SSH accepts keys only, as user `admin`.

## How it is put together

```mermaid
flowchart LR
  B["Browser"] -->|HTTPS| N
  P["Phone, scripts, assistants"] -->|HTTPS with a token| N
  S["Text screen"] --> N
  subgraph Server
    N["nuvorad<br/>dashboard and API, no rights"] -->|fixed list of requests| H["nuvora-helper<br/>administrator"]
    H --> A["Apps<br/>each in its own sandbox"]
    H --> D["Drives, network, updates"]
    V["nuvora-voice<br/>speech"] --> N
  end
```

## Documents

| For | Read |
|---|---|
| Something does not work | [Troubleshooting and recovery](docs/TROUBLESHOOTING.md) |
| What changed | [Changelog](CHANGELOG.md) |
| What is tested and what is not | [Status](docs/STATUS.md) |
| How it is put together | [Architecture](docs/ARCHITECTURE.md), [Security](docs/SECURITY.md) |
| Building the image, adding a board | [Building](docs/BUILDING.md), [Other boards](docs/PORTING.md) |
| Video, NPU and GPU | [Acceleration](docs/ACCELERATION.md), [Hardware support](docs/HARDWARE_SUPPORT.md), [Benchmarks](docs/BENCHMARKS.md) |
| Compared with HomeDroid | [Feature audit](docs/HOMEDROID_FEATURE_AUDIT.md) |
| Working on the code | [AGENTS.md](AGENTS.md) |

## Licence

GPL-3.0. Large parts of the features and app recipes come from [HomeDroid](https://github.com/sudiptacmd/homedroid), also GPL-3.0. The image for the ZERO 3E contains proprietary Rockchip parts; see [THIRD_PARTY.md](THIRD_PARTY.md) before you pass an image on.
