**Not yet started on any of the new boards.** Their images are built and tested on ARM64 servers, but a server is not the board. See [Other boards](https://github.com/AvishakeAdhikary/nuvora-os/blob/main/docs/PORTING.md).

**New: images for more machines**

- **Raspberry Pi 4 and 5**, with the 400, the 500 and the Compute Modules 4 and 5. One image for all of them.
- **Radxa ROCK 5B.**
- **ARM machines that start with UEFI**, such as servers. The Orange Pi 5 and 5 Plus can use it too, after you put open UEFI firmware on them.
- **Updates go back by themselves** on all of them when a new version does not start.

**For people who want to add a board**

- A guide, a script that starts a new board from a similar one, and a check that finds most mistakes within a second.

**Fixed**

- **Security:** with the agent switched on, an installed app that tried on purpose could have talked to it as if it were Home Assistant. The same check could now and then refuse the voice assistant, so that a spoken question got no answer when speech runs on another machine. Both ends of a connection are compared now.
- On a machine without a sound card there was sometimes no sound output after a start. Home Assistant then lost its speaker, and the voice assistant started again and again.
- Signing in over SSH no longer starts a second sound service.

**Good to know**

- Which file: `radxa-zero-3e`, `radxa-rock-5b`, `raspberry-pi`, `arm64-uefi`, or `pc-x86-64`. A running server finds its own update.
- Speech and object detection run on the NPU of the ZERO 3E only. Other machines use the processor, or another server.
- A Raspberry Pi needs a network cable, and a loader from 2023 or newer.
- The Vicharak Axon is not possible yet: there is no loader or kernel for it that can be passed on.
