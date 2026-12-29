**Not yet tested on a real board.** See [Status](https://github.com/AvishakeAdhikary/nuvora-os/blob/main/docs/STATUS.md).

**New**

- **Set up without a browser.** With a monitor and keyboard, or a serial cable, the server asks for its name, time zone, network, account and SSH keys. Afterwards the screen shows its address, load and problems, with a menu to repair the network, restart apps or go back to an older version.
- **Remote drives.** Use folders on Windows computers, NAS devices and other servers (SMB, NFS, SFTP) for files, media and backups. They come back by themselves when the other computer does.
- **More control over drives.** Create, delete and enlarge partitions, mount drives after every start, and move an app or the media library to another drive.
- **Disk memory.** Programs that do nothing can move to an encrypted part of a drive, so more real memory is left. Off by default.
- **Sliders for memory and processor limits.** They stop at what your machine really has.
- **A small OLED display** (SSD1306 or SH1106) shows the address, load, storage and problems. The Performance page has its settings and a live copy.
- **More room on small cards.** The system uses 4 GB less, and grows to the whole card by itself.
- **Movement in the dashboard,** which stays still if your device asks for less motion.

**Good to know**

- The new layout for small cards needs a newly written card. Servers that are already installed keep their layout and still get updates.
- Disk memory does not give the NPU more memory directly. The NPU works in the normal memory, and disk memory moves other programs out of its way.
- Data of apps cannot live on a remote drive, because databases break when the network stops.

To install on a card, write the `.img.xz` file. A running server finds the `.update` file by itself on its Updates page.
