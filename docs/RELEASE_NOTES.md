**Not yet started on any of the new boards.** Their images are built and tested on ARM64 servers, but a server is not the board. See [Other boards](https://github.com/AvishakeAdhikary/nuvora-os/blob/main/docs/PORTING.md).

**New: images for more machines**

- **Raspberry Pi 4 and 5**, with the 400, the 500 and the Compute Modules 4 and 5. One image for all of them.
- **Radxa ROCK 5B.**
- **ARM machines that start with UEFI**, such as servers. The Orange Pi 5 and 5 Plus can use it too, after you put open UEFI firmware on them.
- **Updates go back by themselves** on all of them when a new version does not start.

**Fixed**

- **The dashboard could restart during a large download or upload,** and the download was lost. A file that waited for a slow card counted as memory of the service, until the system ended it at its limit. This affects all earlier versions, on every machine. Large files are now written piece by piece.
- If a restart or a power cut interrupts a job, a message in the inbox now says which one.
- Signing out and straight in again could show the sign-in page once more.

**For people who want to add a board**

- A guide, a script that starts a new board from a similar one, and a check that finds most mistakes within a second.

**Good to know**

- Which file: `radxa-zero-3e`, `radxa-rock-5b`, `raspberry-pi`, `arm64-uefi`, or `pc-x86-64`. A running server finds its own update.
- Speech and object detection run on the NPU of the ZERO 3E only. Other machines use the processor, or another server.
- A Raspberry Pi needs a network cable, and a loader from 2023 or newer.
- The Vicharak Axon is not possible yet: there is no loader or kernel for it that can be passed on.
