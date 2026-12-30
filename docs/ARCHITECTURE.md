# Architecture

Decisions are fixed here and change only when a measurement says so.

## Layers

| Layer | Choice | Why |
|---|---|---|
| Bootloader | Radxa U-Boot 2017.09, unmodified, at sectors 64 and 16384 | Known to boot this board |
| Kernel | Radxa `6.1.84-10-rk2410-nocsf`, then newer only after benchmarks | NPU and video need the vendor kernel |
| Userspace | Minimal Debian 12, systemd, systemd-networkd | Radxa publishes RK3566 packages for Bookworm only |
| Core | Rust: `nuvorad` (API) and `nuvora-helper` (privileged) | Small, no runtime needed |
| Dashboard | Vue 3 and Vite, static files | No Node on the device |
| Apps | systemd units | No container daemon |

A folder in `board/` describes each machine: `board.env` says processor type, start method and partitions, and the rest holds what differs. The build scripts and tests read it. The table above is the ZERO 3E. A PC uses Debian's own kernel, shim and GRUB, all signed for Secure Boot.

`board/layers/` holds what several machines share. There are three ways of starting, chosen by `START`:

| `START` | Machines | Chooses the slot | Trial start of a new version |
|---|---|---|---|
| `extlinux` | ZERO 3E, ROCK 5B | `extlinux.conf`, read by U-Boot | The new slot counts its own starts and goes back after three |
| `grub` | PC, ARM with UEFI | `grub.cfg`, read by Debian's signed GRUB | The same. GRUB also counts, and takes the other slot when a kernel cannot be loaded |
| `pi` | Raspberry Pi | `autoboot.txt` on the first partition, read by the Pi's firmware | The firmware starts the other slot once when asked right before a restart. The good slot counts and asks, so any failure ends in the good slot |

On a Raspberry Pi each slot has a FAT partition with its start files, because the firmware reads nothing else. `pi-start` copies them there from `/boot`.

## Card layout of the ZERO 3E

| # | Name | Size | Format | Purpose |
|---|---|---|---|---|
| - | bootloader | first 16 MiB | raw | idbloader and U-Boot |
| 1 | `config` | 16 MiB | FAT | SSH key and settings before first boot, boot logs after |
| 2 | `boot` | 512 MiB | ext4, bootable attribute | `extlinux/`, and one directory per slot with kernel, initramfs, device tree and overlays |
| 3 | `root-a` | 2 GiB | ext4 | System slot A |
| 4 | `root-b` | 2 GiB | ext4 | System slot B |
| 5 | `data` | rest | ext4 | Everything that must survive an update |

The image ships with a small `data` partition that grows on first boot. Updates write only the inactive root slot and its boot directory. `/data` holds apps, app data, secrets, core state, SSH host keys and the journal.

## Drive layout of a PC

| # | Name | Size | Format | Purpose |
|---|---|---|---|---|
| 1 | `efi` | 64 MiB | FAT | Debian's signed shim and GRUB |
| 2 | `config` | 16 MiB | FAT | As above |
| 3 | `boot` | 768 MiB | ext4 | `grub/`, and one directory per slot |
| 4, 5 | `root-a`, `root-b` | 3 GiB each | ext4 | System slots |
| 6 | `data` | rest, or the size chosen when installing | ext4 | As above |

**Installing** (`core/helper/src/install.rs`) copies the running system from the stick to a drive, compares it, and adds an entry to the firmware. Every installed drive gets a number of its own in its partition ids, kept in `/boot/disk-id` and on the kernel command line (`nuvora.disk=`). So the stick and the drive, or two installed drives, can be connected together. All images carry the number 8000.

## Updates and rollback

1. Download the update from the newest GitHub release. Its SHA-256 has to be the one GitHub lists for that release. Then write it to the inactive slot, and read it back.
2. Set that slot as default with three trial boots.
3. An initramfs script counts each trial boot. When none are left, it selects the previous slot and reboots.
4. `nuvora-boot-ok` marks the slot good once the core, network, SSH and data mount are healthy. If they are not after a few minutes, it restarts the board, which uses up the trial boots.
5. `use-other-version.txt` on the FAT drive makes the initramfs switch versions, so a PC is enough to go back.

The hardware watchdog restarts a system that hangs. **Limit:** a kernel that fails before the initramfs runs is not counted, because U-Boot 2017.09 has no boot counter. That case needs the card edited on a PC, which the troubleshooting guide covers. A PC does not have this limit: GRUB counts trial starts itself (`grub/tried`), and goes on with the other slot at once if a kernel cannot be loaded.

```mermaid
flowchart TD
  A["Update found on GitHub"] --> B{"SHA-256 as GitHub lists it?"}
  B -->|no| X["Refused, nothing changes"]
  B -->|yes| C["Written to the slot that is not in use, read back"]
  C --> D["Restart: the new slot starts on trial"]
  D --> E{"Core, network, SSH and data healthy?"}
  E -->|yes| F["Slot marked as good"]
  E -->|"no, three times"| G["The slot before starts again"]
```

On a Raspberry Pi one failed trial is enough to go back.

## Core

```mermaid
flowchart TB
  subgraph Outside
    W["Browser, phone, scripts"]
    G["Page of an app behind the sign-in"]
  end
  subgraph "Without rights"
    N["nuvorad"]
    V["nuvora-voice"]
    C["nuvora-console"]
    P["nuvora-panel"]
  end
  subgraph Administrator
    H["nuvora-helper"]
  end
  W -->|"443, 8443: HTTPS"| N
  G -->|"8444: HTTPS"| N
  C -->|same API, session of the person| N
  V -->|"10302: speech elsewhere"| N
  HA["Home Assistant"] -->|"10301: agent"| N
  P -.->|reads the state file| N
  N -->|typed requests, Unix socket| H
  N --> DB[("SQLite in /data/nuvora")]
  H --> U["systemd: apps, own containers, deployments"]
  H --> S["Drives, firewall, updates, accounts"]
```

- `nuvorad` runs as user `nuvora` with no capabilities. It serves the API and dashboard over HTTPS, using sockets passed by systemd. Port 80 leads to the certificate and to HTTPS.
- `nuvora-helper` runs as root and listens on a Unix socket that only `nuvora` can open. It accepts a fixed set of typed requests. It never runs a shell command supplied by a client.
- Accounts use Argon2id. Session tokens are stored hashed. State-changing requests need a same-origin check.
- State is one SQLite database in `/data/nuvora`.
- Stored passwords are sealed with a main key in `/data/nuvora/vault.json`. That key is kept twice: locked with the serial number of the machine (on a PC the id of its mainboard) and with the recovery key. The helper unlocks it at start and hands `nuvorad` a copy in memory (`/run/nuvora/key`).

## People

- **Rights.** Groups give each area (apps, files, network and so on) the level "see" or "change", and single apps on top. `rights.rs` holds one table with the permission of every API address. An address that is missing there is refused, and a test fails.
- **Accounts in the system.** Each account of the dashboard is also a user in the system, numbered from 3000. Numbers are never given out twice, because files may still carry them. `nuvorad` sends the helper the whole list, and the helper makes the system match it. Private files are in `/data/people/<number>/files`.
- **Walking through folders.** `nuvorad` opens each part of a path by itself and never follows a link, so a private folder cannot lead it to files of the server.
- **App pages.** For an app behind the sign-in, the firewall redirects its port to `nuvorad` on 8444, which finds out from the kernel which port was meant. It checks session and rights on every request, takes its own cookies and made-up names out, and passes the rest on, WebSocket connections included. Other programs on the machine reach the app directly.
- **Log of changes.** The checksum of each entry includes the one before. The helper writes down the newest every hour in a file that `nuvorad` can read but not change.
- **Older versions.** The database only gets new tables and columns that 0.4 ignores, so going back keeps working.

## Drives and memory

- The helper remembers drives by the identity of their file system and mounts them under `/media` before any app starts. A drive that is pulled out stops only what lives on it. An app whose drive is missing does not start, so an empty folder is never taken for its data.
- Moving an app or the media library copies, compares every file, and then mounts the new folder over the old place. The original is deleted last. A move that was cut off is undone at the next start.
- **Disk memory** is swap on a partition or in a file, encrypted by dm-crypt with a random key that is lost at power-off. It has a lower priority than compressed memory. The NPU and GPU have no memory of their own on this chip and cannot use it directly.
- **Remote drives** (SMB, NFS, SFTP) can vanish at any time, and a program that touches one then waits. Each has its own thread in the helper with time limits. The dashboard reads the state from `/run/nuvora/remotes.json` and never asks the folder. After two failed checks the drive is let go and connected again later. App data is not allowed there.

## Graphics cards on a PC

`graphics.rs` in the helper finds the cards. NVIDIA's open kernel module is built with the image for its exact kernel (`build/nvidia.sh`). It does not start by itself. When the owner switches it on and accepts the licence, the helper downloads NVIDIA's package, checks its SHA-256 and unpacks only the needed libraries and firmware into `/data/nuvora/nvidia`. NVIDIA's installer never runs. After an update of the system the package that fits the new module is fetched by itself.

Apps with `gpu = true` in their manifest get the device files and libraries read-only. A language model fills the card's memory first, up to the limit the owner set. The rest lies in normal memory. What exceeds the app's memory limit is read from the drive again when needed.

nouveau, the free driver, is switched off, because it would take the card first. The screen uses the picture that the firmware set up.

## Screens

- `nuvora-console` runs on HDMI and in place of the login prompt on the serial line. It starts early, plays a character animation that `scripts/bake-console.mjs` made beforehand, then shows the setup, the state or the menu. It has no rights: it uses the same API as the dashboard with the session of whoever signs in. `nuvora.console=0` on the kernel command line turns it off.
- `nuvora-panel` draws the OLED over I2C and writes a copy for the dashboard. It has access to that bus only.
- Both read `/run/nuvorad/status.json`, which holds nothing secret, and the setup code from `/run/nuvora-screen/code`, which only they can read.

## Sound and voice

One PipeWire service runs as `nuvora-audio` and stays off until it is switched on. Bluetooth comes from BlueZ and a USB adapter. A speaker group is one combined output with a delay per speaker. Apps reach it through one socket.

The voice assistant is two parts: a satellite that listens for the wake word, and `nuvora-voice`, which offers speech recognition (NPU, or processor) and speech output to Home Assistant over the Wyoming protocol. Home Assistant understands the commands.

**Own wake words.** The satellite only knows trained wake words. So `nuvora-voice` listens to the same microphone with a small speech model that writes down sounds, compares them with the sounds of the owner's words, and then tells the satellite to start listening, as a button on it would. How a word sounds comes from a pronunciation list, from the built-in voices saying it, and from the owner's own voice after teaching. In the background the voices then say each word again, and versions that are not recognised are learned as well.

**Models on the NPU.** Rockchip's library ends the whole process when it refuses a model. A child process therefore tries each model first and compares its answer with a stored one.

## Agent

Off by default. While it is off, Home Assistant's own assistant answers, and nothing below is used by voice.

When it is on, Home Assistant still handles the sentences it knows by itself, which is fast and needs no model. It sends everything else to `nuvorad` on 127.0.0.1:10301 (Wyoming protocol, connections from root only). There the owner's own commands are compared first. Anything else goes to the chosen model, over the OpenAI or the Anthropic protocol, together with the allowed tools. The model may use tools for a limited number of rounds before it has to answer. Home Assistant's tools come from its own interface for assistants, so it decides which devices are shared.

Switching the agent on or off changes the voice pipeline over by itself.

Home Assistant's interface for assistants also offers prompts and documents. The agent gets its prompt and may read its documents. The dashboard lists the tools, and each one can be switched off.

## AI on other machines

Speech recognition, voices, own wake words and object detection each have a place: this server, another NuvoraOS, a provider with the OpenAI protocol, or a speech server with the Wyoming protocol. `offload.rs` holds the places and the keys. `nuvora-voice` knows no key: it asks `nuvorad` on 127.0.0.1:10302, which sends the sound or text on. If the other side fails or takes too long, this server does the job itself, if that is allowed and the app is installed. Own wake words can only go to another NuvoraOS in the same network, because that sends everything the microphone hears.

Another NuvoraOS answers with a token of the type `ai`, which can do nothing else. It takes four such requests at a time.

## Home Assistant

This is the one app that needs Docker, because Home Assistant's own apps are containers. Its Docker lives in the app's folder with its own socket and data, and is removed with it. Nothing else uses it.

## Your own containers

`own.rs` in `nuvorad` reads a `docker run` command or a Compose file and turns it into a form. What it leaves out for safety, it says. Nothing of the original text is ever run. `own.rs` in the helper then does the work:

- The image is pinned by its digest and unpacked by `skopeo` and `umoci` with moved user numbers. Root inside the container is a number above 600,000,000 outside that owns nothing else.
- systemd starts each container with `crun`. There is no daemon. The list of allowed system calls is the one Docker uses (`scripts/seccomp.py`).
- Each app has its own network with a private address. Its containers find each other by name. The firewall lets them reach the internet and your network, but no inner service of this server and no other own app.
- A port on the server is a systemd socket that passes connections into that network. UDP goes through the firewall.
- Each new image is a new release beside the old one, so going back works as with other apps.

## Memory of the services

Each service has a memory limit. A file that is written but not on the disk yet counts as memory of whoever writes it, so a fast network with a slow card can fill the limit and the kernel ends the service. `append_stream` in `nuvorad` therefore brings every 8 MB onto the disk before it takes more. Use it for everything large. `MemoryHigh` slows a service down before `MemoryMax` is reached, and `api.py` checks with a real download that the limit stays far away.

## Threads

- Requests are answered by a few threads that never wait for a disk, a password hash or a model. Such work has threads of its own.
- The database has one connection that writes and three that read. Readers never wait for a writer. A separate thread brings the changes onto the card.
- In the helper, changes to the same app wait for each other, and all others go on.
- The locks made for this are in `core/common/src/sync.rs`. `tests/threads.sh` runs them in every order with up to three interruptions (loom) and watches the tests of the services with ThreadSanitizer. `api.py load` uses a running server as 24 people at once. Such tests find mistakes; they cannot prove that there are none.

## Several machines

A NuvoraOS machine manages another with a token of the type `admin`. Only a fixed list of requests is passed on. Moving an app is a backup, a transfer and a restore, and the old copy stays until you remove it.

## Languages

Pages are written in English. `dashboard/src/lib/i18n.js` swaps texts as they appear, using `dashboard/src/lang/<language>.json`. `scripts/i18n-check.mjs` fails if a text is missing.

## Apps

A manifest in `applications/<id>/app.toml` says how to install, run, limit and check an app. Install methods: `builtin` and `system` (Debian packages already in the image, off until enabled), `archive` (pinned upstream ARM64 build with SHA-256) and `oci` (pinned container image unpacked by skopeo and umoci, run by systemd with `RootDirectory=`).

Each installed release keeps the manifest it came with in `/data/nuvora/system/manifests`. A system update replaces the catalogue, so without that copy an older installed version would be started with the settings of a newer one. An app update copies the data first and goes back by itself if the new version does not answer.

Web deployments use the same sandbox. Each has its own account (`deploy00` to `deploy31`) and a pinned language image. Every app gets its own system user, `ProtectSystem=strict`, a memory limit and its own directory under `/data/apps`. Nothing starts until the owner enables it.

## Ports

`nuvorad` owns the ports 80, 8443 and 8444, and the firewall sends 443 to 8443. Caddy, when installed, uses 443 and 8080, and `nuvorad` redirects a known host name on port 80 to HTTPS.

## Security defaults

No default password. SSH accepts keys only. The firewall allows the dashboard, SSH and mDNS from private networks, and app ports only when the app is enabled. Nothing is exposed to the internet by default.

## Licence

NuvoraOS is GPL-3.0, which allows reuse of HomeDroid's GPL-3.0 code and data with attribution. Radxa and Rockchip binaries keep their own licences; see [THIRD_PARTY.md](../THIRD_PARTY.md).
