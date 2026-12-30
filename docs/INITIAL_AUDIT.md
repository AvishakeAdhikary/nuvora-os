# Initial audit

Inspected 2026-12-24. Everything here was read from the files named; nothing was run on a board. Hardware claims carry the labels defined in [AGENTS.md](../AGENTS.md).

## Workspace

| Path | Contents | Treatment |
|---|---|---|
| `homedroid/` | HomeDroid 2.0.2 checkout, commit `8098b38f4fb2fedaacaa8ac46fc0fb408b6efda3`, GPL-3.0. Compared again with 2.1.1, commit `9a5e609f`, for 0.4.0 | Read-only. Deleted after 0.8.0; it can be cloned again from its public repository at that commit |
| `radxa-reference/` | Official Radxa image, `.img.xz` and unpacked `.img` | Read-only. Deleted after 0.8.0; Radxa still offers the file, see the checksum below |
| `nuvora-os/` | This repository | All work happens here |

## Reference image

| Item | Value |
|---|---|
| Release | `radxa-build/radxa-zero3` tag `rsdk-b1`, built 2025-07-15 |
| `.img.xz` SHA-256 | `47b70ec81377f618505951fc9b4c40784e983c7fdff9706fdf79c13b6cd20730` (matches the digest GitHub publishes for the asset) |
| `.img` SHA-512 | `4b8b58d08acfad23fb7c9679d4d8404133cddb0536cd95aa5a03e8b8bf85a1bad1793808e55c4f0758323d5556d3155aa32baad87649568dc3b69ff7a3050207` (identical to decompressing the `.xz`) |
| Distribution | Debian 12.11 "bookworm", KDE edition, 1,874 packages, about 5.2 GB installed |
| Kernel | `6.1.84-10-rk2410-nocsf`, Radxa vendor (BSP) kernel, GCC 12.2 |
| Bootloader | U-Boot 2017.09, package `u-boot-radxa-zero3 2017.09-51-4db083c` |
| Device tree | `rk3566-radxa-zero-3e.dtb`, model "Radxa ZERO 3" |

### Disk layout (GPT, 512-byte sectors)

| Region | Start | Size | Content |
|---|---|---|---|
| idbloader | sector 64 | up to 8 MiB | Rockchip first-stage loader (`RKNS` header) |
| `u-boot.itb` | sector 16384 | up to 8 MiB | FIT image: U-Boot, ATF |
| Partition 1 | 32768 | 16 MiB | FAT, `/config` (rsetup first-boot files) |
| Partition 2 | 65536 | 300 MiB | FAT, EFI system partition, empty |
| Partition 3 | 679936 | 7.2 GiB | ext4 root, GPT "legacy boot" attribute set |

### Boot sequence

U-Boot tries `usb0 mmc1 nvme0 nvme1 mmc0 mtd2 mtd1 mtd0 pxe dhcp` in that order. On each device it looks at partitions with the GPT bootable attribute and loads `extlinux/extlinux.conf`, or a boot script if there is none. `extlinux.conf` uses `fdtdir`, and this U-Boot also supports `fdtoverlays`. The console is `ttyFIQ0` at 1,500,000 baud.

### Services and defaults worth knowing

- First boot runs `/config/before.txt`, which creates `radxa/radxa` and `rock/rock` with sudo. **NuvoraOS must not carry this over.**
- Enabled at boot: NetworkManager, avahi, CUPS, dnsmasq, Samba (including the AD domain controller unit), wpa_supplicant, zram swap (zstd, 50%), `rknpu2`, rsetup.
- `rknpu2.service` runs `rknn_server`, a debugging bridge for PC tools. On-device inference does not need it.
- The kernel must be stored uncompressed for this boot flow (`uncompress-kernel` hook).

### Package sources

Debian Bookworm plus `radxa-repo.github.io/bookworm` and `/rk3566-bookworm`. On the audit date `rk3566-trixie` returned 404. The Radxa repo has moved to kernel `6.1.84-18`, but `6.1.84-10` is still on the `radxa-pkg/linux-rk2410-nocsf` GitHub release with SHA-256 digests. The image's Mesa 24.2 build was not in the Radxa indexes checked, so the exact image cannot be rebuilt from today's repositories.

## Answers to the eight audit questions

1. **What already works.** The official stack boots, and the kernel has drivers for the video codec, 2D engine, GPU, NPU, Ethernet, USB 3 and thermal control. This comes from the image; the board has not been tested yet.
2. **What must be preserved.** Kernel `6.1.84-10`, the ZERO 3E device tree, U-Boot at its exact offsets, Radxa and Rockchip udev rules, MPP, RGA and RKNPU2 libraries.
3. **What must be replaced.** KDE and everything graphical, default accounts, NetworkManager, rsetup's first-boot scripts, and all of HomeDroid's Android layer.
4. **What can be reused.** HomeDroid's app catalogue, resource estimates, media linking logic, validation rules and MCP tool design. See the [feature audit](HOMEDROID_FEATURE_AUDIT.md).
5. **What acceleration is realistic.** Hardware video decode and encode, 2D scaling and NPU inference look achievable. See the [assessment](ACCELERATION_ASSESSMENT.md).
6. **What is missing.** The NPU is disabled in the device tree, no OpenCL driver is registered, FFmpeg in the image has no Rockchip support, and the kernel has no NTFS driver.
7. **Biggest risks.** Dependence on a vendor kernel, no serial console for boot failures, Jellyfin untested upstream on RK356x, limited rollback support in the old U-Boot, and a single microSD card.
8. **What the first build contains.** Minimal Bookworm, the exact vendor kernel, the NPU overlay, wired networking, key-only SSH, a firewall, and boot logging readable from any PC.
