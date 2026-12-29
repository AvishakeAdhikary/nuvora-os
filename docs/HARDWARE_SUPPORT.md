# Hardware support: Radxa ZERO 3E

Status comes from `rk3566-radxa-zero-3e.dtb` and the kernel configuration in the reference image. "Enabled" means the node is `okay` and a driver is built. It does not mean tested.

## Board

| Item | Value | Source |
|---|---|---|
| SoC | RK3566, 4x Cortex-A55 | Device tree |
| CPU clock | Radxa quotes up to 1.6 GHz. The device tree lists 408-1800 MHz; which steps a given chip uses is decided at boot | Radxa docs, device tree |
| RAM | 8 GB on the target board | Owner |
| Storage | microSD. Radxa lists eMMC for the 3W only, so **eMMC is not applicable** | Radxa docs |
| USB | USB-C 1: USB 2.0 OTG and 5 V power input. USB-C 2: USB 3.0 host | Radxa docs |
| Display | Micro HDMI, 1080p60 | Radxa docs |
| Network | Gigabit Ethernet, PoE with an optional HAT. No Wi-Fi or Bluetooth on the 3E | Radxa docs |

## What to add for sound, voice and cameras

The ZERO 3E has no Bluetooth, no microphone and no headphone socket. Everything below is USB, and one USB port is free. **None of it has been tested on the board.**

| For | You need |
|---|---|
| Several devices at once | A USB hub with its own power supply |
| Bluetooth speakers | A USB Bluetooth adapter that Linux supports, for example with a Realtek RTL8761B or CSR8510 chip. Plan one adapter for two or three speakers; NuvoraOS spreads speakers over several adapters |
| Voice assistant | A USB microphone, or a USB conference speaker, which has both and removes its own echo |
| Wired speakers | A USB sound card, or HDMI |
| Camera | A USB camera that sends MJPEG, which nearly all do |

## Device tree and drivers

| Function | Node | Status | Driver | Notes |
|---|---|---|---|---|
| Ethernet | `ethernet@fe010000` | Enabled | `dwmac-rk`, Motorcomm PHY | RGMII |
| microSD | `mmc@fe2b0000` | Enabled | `dw_mmc` | Boot device |
| eMMC controller | `mmc@fe310000` | Enabled | `sdhci-of-dwcmshc` | Nothing attached on the 3E |
| USB 3 host | `usbhost/usb@fd000000` | Enabled | `dwc3` | UAS and mass storage are modules |
| USB OTG | `usbdrd/usb@fcc00000` | Enabled | `dwc3` | Shares the power connector |
| GPU | `gpu@fde60000` | Enabled | Panfrost; vendor `bifrost_kbase` blacklisted | One driver at a time |
| NPU | `npu@fde40000` | **Disabled** | RKNPU (built in) | Enable with `rk3568-npu-enable.dtbo`, which also reserves 128 MB for contiguous buffers |
| Video decoder | `rkvdec@fdf80200` | Enabled | MPP service | H.264, HEVC, VP9 |
| Video decoder (older formats) | `vdpu@fdea0400` | Enabled | MPP service | |
| Video encoder | `rkvenc@fdf40000` | Enabled | MPP service | H.264, HEVC |
| JPEG decode, encode | `jpegd@fded0000`, `vepu@fdee0000` | Enabled | MPP service | |
| 2D engine | `rk_rga@fdeb0000` | Enabled | Multi-RGA | RGA2 generation |
| Deinterlacer | `iep@fdef0000` | Enabled | MPP service | |
| Thermal sensors | `tsadc@fe710000` | Enabled | `rockchip-thermal` | CPU passive trips at 75 and 85 °C, critical trip at 115 °C |
| Watchdog | `watchdog@fe600000` | Present, no status property (enabled by default) | `dw_wdt` | Used for failed-boot recovery |
| Random numbers | `rng@fe388000` | Enabled | `rockchip-rng` | |
| Crypto engine | `crypto@fe380000` | Disabled | | Not needed: ARMv8 AES, SHA and GHASH instructions are enabled in the kernel |
| Crash log | `ramoops@110000` | Enabled | `pstore` | Survives a warm reboot |
| Camera | `rkisp`, `csi2-dphy*` | Disabled | `rkisp` | Overlays exist for the Radxa 8M and Raspberry Pi cameras |
| SATA, PCIe | several | Disabled | | Not routed for use on this board |
| Status LED | `gpio-leds/board-led` | Enabled | `leds-gpio` | Heartbeat |

GPIO, I2C, SPI, PWM and UART are available through overlays in the reference image. NuvoraOS ships the same set.

## Small display (UNVERIFIED)

An OLED with 128 by 64 points and an SSD1306 or SH1106 chip, over I2C. Connect it with the power off: VCC to pin 1 (3.3 V, never 5 V), SDA to pin 3, SCL to pin 5, GND to pin 9. Switch it on under Performance, Small display. The first time needs a restart, because `rk3568-i2c3-m0` has to enable the bus.

## Kernel features that matter to a server

| Feature | State | Consequence |
|---|---|---|
| cgroups v2, memory and CPU limits, seccomp, user namespaces | Built in | systemd sandboxing and limits work |
| Pressure information (PSI) | Built, off by default | Enabled with `psi=1` |
| AppArmor | Built, not in the default LSM list | Switched on by the kernel command line (`security=apparmor`). UNVERIFIED on the board |
| nftables, WireGuard, TUN, NFS server, CIFS, FUSE, dm-crypt, overlayfs | Modules | Available |
| exFAT, Btrfs, F2FS | Modules | Available |
| NTFS | Not built | Use `ntfs-3g` (FUSE) |
| nftables `fib` | Not built (`NFT_FIB_IPV4`) | Do not use `fib` in firewall rules |
| Module signing | Off | Kernel modules are not verified at load time |
| Default CPU governor | `ondemand` | Kept until benchmarks say otherwise |
