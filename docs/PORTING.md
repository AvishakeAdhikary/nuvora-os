# Other boards, and how to add one

## Images

| Image | For | Starts with | State |
|---|---|---|---|
| `radxa-zero-3e` | Radxa ZERO 3E | U-Boot | See [STATUS.md](STATUS.md) |
| `pc-x86-64` | PCs with UEFI | GRUB | See [STATUS.md](STATUS.md) |
| `arm64-uefi` | ARM servers and boards that start with UEFI | GRUB | UNVERIFIED on any machine |
| `raspberry-pi` | Raspberry Pi 4, 400, 5, 500, Compute Modules 4 and 5 | The Pi's own firmware | UNVERIFIED on any board |
| `radxa-rock-5b` | Radxa ROCK 5B (RK3588) | U-Boot | UNVERIFIED on the board |

UNVERIFIED means that the image is built and its files, its programs and its updates are tested on ARM64 servers, but nobody has started it on that board yet. If you do, please open an issue with the result, good or bad.

## What works where

| | ZERO 3E | ROCK 5B | Raspberry Pi | ARM with UEFI | PC |
|---|---|---|---|---|---|
| Dashboard, apps, users, updates with a way back | yes | yes | yes | yes | yes |
| Speech and object detection on the NPU | yes | no | no NPU | no | no |
| Video conversion in hardware | yes | expected | no | depends | Intel, AMD, NVIDIA |
| Language model on the graphics chip | yes | no | no | no | graphics card |
| Small display on pins 3 and 5 | yes | yes | yes | no | no |
| Installing on another drive | no | no | no | yes | yes |

- **ROCK 5B:** its NPU is a different one. The models here are converted for the RK3566 and do not run on it, so speech and object detection use the processor, or another server. Its graphics chip needs a closed driver from ARM or a newer Mesa than Debian 12 has.
- **Raspberry Pi:** use a wired network. Wi-Fi and the built-in Bluetooth are not set up. The board's own loader must be from 2023 or newer, because older ones cannot start a second version on trial. Update it once with the "Bootloader" image in Raspberry Pi Imager. It starts from a microSD card only.
- **Orange Pi 5 and 5 Plus:** write the open firmware [edk2-rk3588](https://github.com/edk2-porting/edk2-rk3588) as its authors describe, set it to Device Tree and Mainline, then use the `arm64-uefi` image from a USB stick. An image that needs no such step is BLOCKED: the maker's kernel and loader are not offered as fixed packages with checksums.
- **Vicharak Axon:** BLOCKED. There is no loader or kernel for it that can be pinned and passed on, and `edk2-rk3588` does not list it. Support is on its way into the ordinary Linux kernel. When a released kernel and a U-Boot have it, it needs only a folder as described below.
- **32-bit ARM, RISC-V and PCs without UEFI** are not supported.

## Add a board

What an image is made of. Later parts win over earlier ones:

```mermaid
flowchart LR
  A["rootfs/ and board/packages.txt<br/>the same for all"] --> I["Image"]
  L["board/layers/<br/>uefi, card, rockchip"] --> I
  B["board/NAME/<br/>board.env, vendor.lock, cmdline, rootfs"] --> I
  I --> E{"START in board.env"}
  E --> U["extlinux: U-Boot"]
  E --> G["grub: UEFI"]
  E --> P["pi: firmware of the Raspberry Pi"]
```

You need a kernel and a loader for it as files that stay available, with a licence that allows passing them on.

1. **Start from the closest one:**

   ```sh
   scripts/new-board.sh radxa-rock-5a radxa-rock-5b "Radxa ROCK 5A"
   ```

   Take a board with the same way of starting (`START` in `board.env`): `extlinux` for U-Boot, `grub` for UEFI, `pi` for Raspberry Pi. A board with UEFI usually needs no folder of its own, because `arm64-uefi` fits.
2. **Edit `board.env`.** What the names mean:

   | Name | Meaning |
   |---|---|
   | `LAYERS` | Folders of `board/layers` with files that several boards share: `uefi`, `card`, `rockchip` |
   | `KERNEL`, `DTB` | Version as in `/lib/modules`, and the device tree of the board in that package |
   | `DT_COMPATIBLE` | First word of `compatible` in the device tree. A check compares it, so that a wrong file is noticed |
   | `UBOOT_DIR`, `IDBLOADER_SECTOR`, `UBOOT_SECTOR` | Where the loader lies in its package and on the card. Take the sectors from the maker's image |
   | `OVERLAYS_BUILT`, `OVERLAYS_ENABLED` | Which overlays are compiled, and which are always on |
   | `VENDOR_PACKAGES`, `VENDOR_FILES` | Packages of `vendor.lock` to install, or only to unpack |
   | `PANEL_OVERLAY`, `PANEL_BUS` | What switches on the I2C bus on pins 3 and 5, and its address. **Check this in the schematic:** a wrong bus may be the one of the power chip. Leave both out if you are not sure |
   | `*_MIB` | Sizes of the partitions |

   Leave the partition ids alone. The programs look for them.
3. **Pin the files** in `vendor.lock`: name, version, SHA-256, licence, address. Add them to `THIRD_PARTY.md`.
4. **Set `cmdline`.** Keep `panic=10`: without it, a system that stops early never goes back to the version before.
5. **Put other files** in `rootfs/` in the board's folder. They are copied over those of the layers.
6. **Add the board** to the table above and to the list in `.github/workflows/image.yml`.
7. **Check, build, check:**

   ```sh
   scripts/check-boards.py --links radxa-rock-5a     # finds most mistakes in a second
   sudo BOARD=radxa-rock-5a build/build.sh           # on a machine with the same processor type
   sudo BOARD=radxa-rock-5a tests/image/verify.sh
   ```

8. **Try it on the board:** connect a serial cable first, because it shows why a start fails. Then run `tests/hardware/run.sh`. Only after that may the board be called VERIFIED, for the parts that were tested.

## What a new way of starting has to do

`boot-config` turns the state in `/boot/slots` into the files that the loader reads. A new one needs three things: start slot a or b as told; start the other slot on trial; return to the good slot when the trial fails, even if its kernel never runs. `tests/image/slots.sh` checks that without a board.
