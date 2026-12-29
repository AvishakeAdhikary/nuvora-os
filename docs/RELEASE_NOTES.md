**Not yet tested on a real board or a real PC.** The PC version was tested in a virtual machine. See [Status](https://github.com/AvishakeAdhikary/nuvora-os/blob/main/docs/STATUS.md).

**New: NuvoraOS for ordinary PCs** (64-bit, with UEFI)

- **Try it from a USB stick.** Nothing on your drives changes until you say so. Secure Boot can stay on.
- **Install from the screen or the dashboard.** Choose a drive, type its name, and your account and settings come along. This erases the drive.
- **Safe updates like on the board.** If a new version does not start, the PC goes back by itself.
- **Graphics cards.** Language models use the memory of the card first, then normal memory, then the drive. A slider sets how much of the card they may take. Jellyfin can convert video with the card. For NVIDIA cards you switch the driver on yourself, because parts of it are not open source.
- **All apps** of the ZERO 3E.

**Better**

- The local AI model uses all processor cores by default.
- `nuvora-rescue` also repairs installed PC drives.

**Good to know**

- Which file: `radxa-zero-3e` for the board, `pc-x86-64` for a PC. A running server finds its own update.
- NVIDIA's driver needs a GeForce GTX 16, RTX 20 or newer, and Secure Boot switched off.
- On a PC, speech recognition, voices and object detection run on the processor.
- Do not connect two freshly written USB sticks to one PC at the same time.
