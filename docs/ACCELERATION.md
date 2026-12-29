# Acceleration

**Nothing on this page has been verified on a board yet.** The [assessment](ACCELERATION_ASSESSMENT.md) explains what should work and why. This page says how it is set up and how to test it.

## Test it

Dashboard: System health, Tests. Over SSH:

```sh
sudo nuvora-diag all        # or cpu, gpu, npu, video, zerocopy
```

Each test does real work, checks the result, and passes only if the hardware itself raised interrupts meanwhile. A driver that is merely present is not a pass.

| Test | Work | Pass needs |
|---|---|---|
| `gpu` | Draws with OpenGL ES through Panfrost and reads the picture back | Right pixels, GPU interrupts, not the software renderer |
| `npu` | Finds objects in a picture with YOLOv8, and compares with the processor | Right objects, NPU interrupts |
| `video` | Encodes and decodes 1080p H.264 and H.265 | Decoded picture matches, codec interrupts |
| `zerocopy` | Scales and converts with the 2D engine, also with memory above 4 GB | Right pixels, RGA interrupts |

## How it is set up

| Unit | Driver | Library | Used by |
|---|---|---|---|
| Video | Radxa kernel, `/dev/mpp_service` | Rockchip MPP | Jellyfin through its own ffmpeg (RKMPP) |
| 2D engine | `/dev/rga` | librga | Scaling in Jellyfin |
| NPU | RKNPU, switched on by the `rk3568-npu-enable` overlay | RKNN runtime 2.3.0, which comes with the apps that use it | Object detection, speech recognition, voices and your own wake words |
| GPU | Panfrost | Mesa | OpenGL ES. As an experiment, language models through Vulkan |

## What runs where

Dashboard: Performance, What runs where. Each job is on Automatic until you choose. A part that cannot do a job is greyed out, with the reason.

| Job | NPU | GPU | Video engine | Processor | Automatic uses |
|---|---|---|---|---|---|
| Speech recognition: English, Chinese, Japanese, Korean, Cantonese | Yes | No | No | Yes | NPU |
| Speech recognition: Hindi, Bengali | Yes | No | No | Yes | NPU |
| Voices | Yes, the sound part | No | No | Yes | NPU |
| Your own wake words | Yes | No | No | Yes | NPU |
| Object detection | Yes | No | No | Yes | NPU |
| Language models | No | Experiment | No | Yes | Processor |
| Video conversion | No | No | Yes | Yes | Video engine |

Before a speech job uses the NPU, its model has to give the right answer to a stored test on this very board. A language model has to pass a short test on the GPU. If a test fails, the processor does the job and the page shows why.

The models for voices, wake words, Hindi and Bengali were converted for this project. [scripts/npu](../scripts/npu/README.md) has the method and the results in Rockchip's simulator. The simulator says that the answers are right. It says nothing about speed.

The built-in wake words, such as Okay Nabu, are tiny models inside the speaker program. They always run on the processor.

## Known limits

- **Language models do not run on this NPU.** Rockchip's RKLLM does not support the RK3566. Local AI uses the four processor cores, so use small models. For larger ones, add a computer or service with the OpenAI or Anthropic protocol under AI, Providers.
- **Language models on the GPU** are an experiment. Mesa's Vulkan driver for this GPU generation is unfinished and has to be forced on.
- **Video encoding** reaches about 1080p at 100 frames per second according to Jellyfin. There is no real-time 4K encoding.
- **HDR to SDR conversion** in hardware works on the RK3588 only. On this board Jellyfin would do it on the processor, which is too slow. Play HDR files directly.
- **Jellyfin does not test the RK3566.** If hardware video fails, turn it off in Jellyfin under Playback, and use direct play.
- **8 GB boards:** the 2D engine may only reach the first 4 GB of memory. `zerocopy` tests this case separately.
- **OpenCL** is not available with Panfrost here.

## If a test fails

Keep the whole output, and look at `sudo dmesg | grep -iE "rknpu|mpp|rga|panfrost"`. For the NPU, check that `/boot/a/overlays` (or `b`) contains `rk3568-npu-enable`.
