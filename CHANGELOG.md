# Changelog

What changed for people who use NuvoraOS. The files of each version are on the [releases page](https://github.com/AvishakeAdhikary/nuvora-os/releases). A running server finds the newest version by itself.

No version has run on a real board yet. [STATUS](docs/STATUS.md) says what was tested and where.

## 0.8.0 – 2026-12-30

**Added**

- Images for the Raspberry Pi 4 and 5 (with the 400, the 500 and the Compute Modules 4 and 5), the Radxa ROCK 5B, and ARM machines that start with UEFI. On all of them an update goes back by itself when it does not start.
- [A guide](docs/PORTING.md), a script and a check for adding other boards.
- [A trailer](docs/media/trailer.mp4). Its pictures and its music are made by the scripts in `scripts/trailer`.
- A message in the inbox when a restart or a power cut interrupted a job.

**Fixed**

- The dashboard could restart during a large download or upload, because a file that waited for a slow card filled the memory limit of the service. The download was lost. This affects all earlier versions, on every machine.
- Signing out and straight in again could show the sign-in page once more, because a late answer to the old session ended the new one.

## 0.7.0 – 2026-12-30

**Added**

- A version for ordinary PCs with UEFI. It starts from a USB stick without changing anything, and can be installed on a drive from the screen or the dashboard. Secure Boot can stay on.
- Language models use the memory of a graphics card first, then normal memory, then the drive. Jellyfin can convert video with the card. The NVIDIA driver is switched on by the owner.

**Changed**

- The local AI model uses all processor cores by default.
- `nuvora-rescue` also repairs installed PC drives.

**Security**

- With the agent switched on, an installed app that tried on purpose could talk to it as if it were Home Assistant. The same check could now and then leave a spoken question without an answer.

**Fixed**

- Without a sound card there was sometimes no sound output after a start.
- Signing in over SSH no longer starts a second sound service.

## 0.6.0 – 2026-12-30

**Added**

- Speech recognition, voices, own wake words and object detection can each run on this server, on another NuvoraOS or at a provider.
- Your own containers from a `docker run` command, a Compose file or the name of an image, without Docker.
- The agent uses the prompts and documents of Home Assistant, and each of its tools can be switched off.
- German, Korean, Ukrainian and Simplified Chinese.

**Changed**

- The dashboard stays quick while something else writes to a slow card.

**Fixed**

- Several rare mistakes that needed two things in the same instant.

## 0.5.0 – 2026-12-29

**Added**

- Accounts with groups and permissions, down to single apps. Private files and a terminal for each person.
- Passkeys, codes from an authenticator app, and backup codes.
- A sign-in in front of the pages of apps.

**Changed**

- The dashboard answers only over HTTPS, with a certificate made on the server. Scripts that use `http://` need the new address or a permission.

**Security**

- Messages about new browsers and guessing, a fresh check before important changes, and a log that shows when somebody altered it.

**Fixed**

- On the very first start the system could lose its data partition while it was growing. Do not write new cards with 0.4.0.

## 0.4.0 – 2026-12-29

**Added**

- Setup without a browser, over HDMI and the serial cable.
- Remote drives over SMB, NFS and SFTP; partitions; moving apps and media to another drive; encrypted disk memory.
- Sliders for memory and processor limits that stop at what the machine has.
- A small OLED display.
- Navidrome and HolyArrs. Tokens with an end date.

**Changed**

- The system takes 4 GB less of a newly written card and grows to fill it.

**Security**

- One device could hold every connection to the dashboard without a password.
- SQLite 3.54, because of CVE-2026-119375.

**Fixed**

- Network folders could not be opened in 0.3.0.
- Sound comes back after a crash of the sound server.

## 0.3.0 – 2026-12-29

**Added**

- Your own wake words in English, Hindi and Bengali.
- An optional agent for voice and chat, private web search, and a page that chooses between NPU, GPU, video engine and processor.
- Limits, environment variables and a configuration editor for every app.
- A logo, start animations and a preview of the dashboard without a server.

**Fixed**

- The Chinese voice could not start in 0.2.2. Another built-in wake word had no effect once the voice assistant had run.

## 0.2.2 – 2026-12-29

The first public version.

**Added**

- Updates from the releases of this repository, without a signing key.
- Hindi and Bengali for the voice assistant. Messages to a Discord channel.

**Changed**

- Rockchip's closed NPU library is not in the image any more. The apps that need it get it from Rockchip.

**Fixed**

- Home Assistant plays sound again after the sound system restarts. Broken downloads continue where they stopped.

## Before 0.2.2

0.1.0 and 0.2.0 were trial versions. 0.2.1 was withdrawn, because its image contained Rockchip's closed library without permission to pass it on.
