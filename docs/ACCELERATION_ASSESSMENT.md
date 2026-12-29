# Acceleration assessment

Three separate questions for each unit: is it **present** in the kernel, is it **enabled** in the shipped configuration, and is it **verified on hardware**? Nothing here is verified yet. The tests are in `nuvora-diag`.

| Unit | Present | Enabled in stock image | Verified on hardware | Expected in NuvoraOS |
|---|---|---|---|---|
| ARMv8 crypto and NEON | Yes | Yes | No | Yes |
| GPU | Yes | Panfrost: yes. Vendor Mali: no | No | OpenGL ES through Panfrost |
| NPU | Yes | **No** | No | Yes, with the overlay |
| Video decode | Yes | Yes | No | Yes, through MPP |
| Video encode | Yes | Yes | No | Yes, up to about 1080p100 according to Jellyfin |
| 2D engine (RGA2) | Yes | Yes | No | Yes, with a RAM caveat |

## CPU

The Cortex-A55 implements ARMv8.2-A. Debian's ARM64 packages target ARMv8.0, so they run everywhere and miss some instructions. Only our own binaries and llama.cpp are built with `-mcpu=cortex-a55`, because they run only on this board. The dot-product instructions matter for INT8 inference; `nuvora-diag cpu` confirms the chip reports them. Clock speed is never forced to maximum.

## GPU: Mali-G52

Two stacks exist and they exclude each other.

| | Panfrost and Mesa | Vendor `bifrost_kbase` and `libmali` |
|---|---|---|
| State in the stock image | Active | Blacklisted; library not installed |
| OpenGL ES | Expected | Expected |
| Vulkan | PanVK, not assumed to work on this GPU | Depends on the libmali build |
| OpenCL | No driver registered in the stock image | Expected from `libmali-bifrost-g52` |
| Licence | Open source | Proprietary |

NuvoraOS starts with Panfrost, as the vendor image does. A headless server has little use for a GPU. OpenCL would mainly serve HDR tone-mapping, which Jellyfin limits to RK3588.

## NPU

The driver is compiled in, but the device tree node, its memory unit and its bus node are all `disabled`. `rk3568-npu-enable.dtbo` turns on all three and reserves 128 MB. Its metadata lists `radxa,zero3` as supported. The runtime in the stock image is `librknnrt` 2.3.0; upstream is at 2.5.0. A model must be converted with a toolkit version that the runtime accepts, so the two are pinned together.

The RKNN runtime is proprietary (RKNN SDK License). Its terms do not clearly allow passing the file on, so it is not in the image: the apps that use it download it from Rockchip.

Marketing figure: about 1 TOPS INT8. What counts is the measured speed of a real model, which M3 reports next to the CPU.

## Video

The path is `jellyfin-ffmpeg` with RKMPP, then Rockchip MPP, then `/dev/mpp_service`. Known limits:

- Jellyfin verifies only RK3588 and describes RK356x as untested.
- Encoding tops out around 1080p at 100 fps, so there is no real-time 4K encoding.
- HDR tone-mapping in hardware is RK3588-only in Jellyfin.
- There is no AV1 decoder expected on RK3566. The kernel option exists because the kernel is shared with other chips.

Frame rate alone does not prove hardware use. The test also checks that the MPP driver recorded activity and that CPU load stayed low.

## Zero-copy

Decoder to RGA to encoder can pass DMA-BUF handles (`drm_prime`) without copying through the CPU. The test compares memory traffic and CPU time with and without a forced copy.

**Risk on 8 GB boards:** RGA2-class hardware commonly addresses only 32 bits. Buffers above 4 GB would then need a bounce copy or fail. M3 tests this directly.
