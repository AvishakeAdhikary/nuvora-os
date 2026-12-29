**Not yet tested on a real board.** See [Status](https://github.com/AvishakeAdhikary/nuvora-os/blob/main/docs/STATUS.md).

**New**

- **Set up without a browser.** With a monitor and keyboard, or a serial cable, the server asks for its name, time zone, network, account and SSH keys. Afterwards the screen shows its address, load and problems, with a menu to repair the network, restart apps or go back to an older version.
- **Remote drives.** Use folders on Windows computers, NAS devices and other servers (SMB, NFS, SFTP) for files, media and backups. They come back by themselves when the other computer does.
- **More control over drives.** Create, delete and enlarge partitions, mount drives after every start, and move an app or the media library to another drive.
- **Disk memory.** Programs that do nothing can move to an encrypted part of a drive, so more real memory is left. Off by default.
- **Sliders for memory and processor limits.** They stop at what your machine really has.
- **A small OLED display** (SSD1306 or SH1106) shows the address, load, storage and problems. The Performance page has its settings and a live copy.
- **More room on small cards.** The system uses 4 GB less, and grows to the whole card by itself.
- **Two new apps.** Navidrome streams your music to any Subsonic app. HolyArrs handles films, shows, music and requests in one app; it is still a beta and contacts its maker's servers unless you switch that off.
- **Find your apps faster.** Running apps come first, and the list can show only running or installed ones.
- **Tokens can end by themselves.** Choose 30 days, 90 days, a year or no end. A token can no longer manage accounts or other tokens.
- **Movement in the dashboard,** which stays still if your device asks for less motion.

**Security**

- One device on your network could hold every connection to the dashboard without knowing a password. Each address now gets a limited share, and unfinished requests are closed after 30 seconds. This affects 0.3.0, so please update.
- SQLite was updated to 3.54, because older versions have a weakness when they open a prepared database file (CVE-2026-119375).

**Fixed**

- **Network folders could not be opened.** In 0.3.0, Samba started, but a part it needs was missing, so every connection failed.
- Sound comes back by itself after a crash of the sound server. Before, the machine stayed silent until a restart.
- Going back to this version from a newer one no longer trips over apps that the newer one installed.

**Good to know**

- The new layout for small cards needs a newly written card. Servers that are already installed keep their layout and still get updates.
- Disk memory does not give the NPU more memory directly. The NPU works in the normal memory, and disk memory moves other programs out of its way.
- Data of apps cannot live on a remote drive, because databases break when the network stops.

To install on a card, write the `.img.xz` file. A running server finds the `.update` file by itself on its Updates page.
