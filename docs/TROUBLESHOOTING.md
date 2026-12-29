# Troubleshooting and recovery

Your apps, files and settings are on their own partition. Nothing on this page erases them, except where it says so in bold.

## It does not appear on the network

1. Wait five minutes on the first start. The card is being prepared.
2. Look at the Ethernet lights and try another cable or port.
3. Try the board's address from your router's device list instead of `nuvora.local`.
4. Turn the board off, put the card in a PC and open `boot-log.txt` on the **NUVORA** drive:

| The log says | Meaning | Do this |
|---|---|---|
| The file is missing | The kernel did not start | Write the image again, or try another card. Then try the official Radxa image to check the board |
| Only stage 1 | The system partition did not start | [Go back to the other version](#go-back-to-the-other-version) |
| Up to stage 2 | Services did not finish starting | The same, or [repair the card](#repair-the-card-with-a-second-card) |
| Stage 3 | It is running | The log lists its address, failed services and kernel warnings |

With a monitor or the serial cable you see the address and problems at once. To see the kernel's own messages instead, add `nuvora.console=0` to the `append` line in `extlinux.conf`.

`boot-log-previous.txt` is the log of the start before. A serial adapter shows more: 1,500,000 baud, 8N1, 3.3 V.

## An update did not work

The new version gets three attempts. If it does not become healthy, the board returns to the previous version by itself, which can take around fifteen minutes. The Updates page then shows which slot failed.

One case is not covered: a kernel that crashes before its first program runs, because this bootloader cannot count attempts. Use the next section.

## Go back to the other version

- **Dashboard:** Updates, "Go back to the other version".
- **From any PC:** put an empty file called `use-other-version.txt` on the NUVORA drive and start the board. It is used once. This needs a kernel that starts.
- **If the kernel does not start:** use a second card and `nuvora-rescue switch`, below.

## Repair the card with a second card

Every NuvoraOS image is also the recovery system. Keep a second card with a version that you know works.

1. Start the board from the second card.
2. **After it has started,** connect the damaged card in a USB reader. The board tries USB first, so a reader that is already connected could be started by mistake.
3. Connect over SSH and run `sudo nuvora-rescue`. It lists the cards and explains the commands:

| Command | Effect |
|---|---|
| `check sda` | Checks and repairs the file systems |
| `switch sda` | Starts the other installed version |
| `reinstall sda FILE.update` | Replaces the system in slot A with an update file from the GitHub releases |
| `reset-login sda` | Makes a new setup code |

To copy files off a damaged card, open Storage in the dashboard, mount its last partition and use Files.

## I forgot the dashboard password

Put an empty file called `reset-dashboard.txt` on the NUVORA drive and start the board. The new code is in `setup-code.txt` on the same drive. Anyone who holds the card can do this.

## I cannot connect over SSH

SSH accepts keys only, as user `admin`. Add your public key on the Security page, or paste it into `authorized_keys.txt` on the NUVORA drive and restart.

## A drive or a remote drive is missing

- **A drive that holds an app or the library:** connect it again. The apps start by themselves. Until then they stay off, so that nothing is written to the wrong place.
- **A remote drive** shows its reason on the Storage page. It is tried again at least every two minutes. "Older devices cannot encrypt SMB": edit it and switch off "Only encrypted", but only in a network you trust.
- **"Another identity than before":** the other computer was set up again, or something pretends to be it. If you set it up again, open Edit and confirm the new fingerprint.

## The small display stays dark

1. Restart once after switching it on. The Performance page shows what is wrong.
2. Check the wires against the names printed on the display. VCC and GND are swapped on some.
3. A picture that is shifted by two points needs the chip SH1106.

## An app does not work

1. Open the app's page. "Show the log" has the latest messages.
2. After a failed update the earlier version is already back. "Go back to …" does the same by hand, and puts back the data from just before the update.
3. Restore a backup on the Backups page. The current data is kept until the restore has worked.
4. If the app was stopped for using too much memory, raise nothing yet: turn off another large app first. Immich, Home Assistant and the AI model are the largest.

## The server says its passwords belong to another board

You put the card in a different board. Open Security, enter the recovery key, and the apps start. Without the key, remove the affected apps and install them again; their files stay, but logins and tokens have to be made new.

## Speakers or the voice assistant do not work

1. Sound page: is sound on, and is the speaker listed? The board has no Bluetooth of its own, so pairing needs a USB adapter.
2. If sound drops out with several Bluetooth speakers, use a second adapter and a hub with its own power supply.
3. Speakers in a group are apart: play the test on the group and move the delay of the one that is early.
4. The assistant does not react: check on the Sound page that the microphone level is not at zero, then use "Connect again" on the Home automation page.

## Asking for help

System health, Tests has a report with addresses, names and secrets removed. Read it before you share it.
