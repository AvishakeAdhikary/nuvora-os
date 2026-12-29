# Security

## What protects the server

| Area | Rule |
|---|---|
| Accounts | No default password. The first account needs a random code that is only on the card. Passwords are stored with Argon2id |
| Sessions | Random tokens, stored hashed. The cookie is HttpOnly and SameSite. Changes need a request from the dashboard itself |
| Guessing | Attempts are limited per address and per account |
| Connections | One address gets at most 64 at a time, and an unfinished request is closed after 30 seconds, so a single device cannot keep others out. Many devices together still can |
| Tokens | For scripts and assistants, stored hashed, with a purpose and an end date. A token can never manage accounts, tokens or stored passwords |
| SSH | Keys only. No root login |
| Firewall | Dashboard, SSH and app ports answer private networks only. An app's port opens when the app is on |
| Core | The web service runs without rights. A small root helper accepts a fixed list of typed requests from it, never a command |
| Apps | One account each, a read-only system, a memory limit, no new rights and a system-call filter. Images and archives are pinned by SHA-256 |
| Updates | Only files whose SHA-256 GitHub lists, over HTTPS, with a release of this project's repository; for this board only, never older than the running version, and read back after writing |
| Secrets | Generated on the server and stored encrypted (AES-256-GCM). The main key is locked to the board's serial number and a recovery key. The dashboard shows them on request, and each request is logged. The report for bug reports removes addresses and secrets |
| Agent | Off by default. Reaching every device, making automations, and starting or stopping apps are separate permissions, also off by default. Once a conversation has read a web page, those tools and all other tool servers are locked for it, because a page can carry instructions. Pages in your own network are never read. Keys are stored encrypted and never shown again |
| Configuration files | The editor in the dashboard opens only an app's own configuration, never follows links, and shows passwords and keys as hidden |
| Remote drives | Passwords are stored encrypted, are on no command line, and are never sent to a server they were not made for. SMB is encrypted unless you allow otherwise. An SFTP server has to show the identity you confirmed. Nothing on a remote drive can run as a program here. The SFTP program runs as a user without rights |
| Disk memory | Encrypted with a random key for each start |
| Text screen and OLED | No rights of their own. The menu needs a sign-in and signs out after five minutes. The setup code is shown until the first account exists, because whoever sees the screen has the board |
| Terminal | Off by default. Asks for the password every time |

## What it does not protect against

- **A cloud model for the agent.** What you say, and what its tools return, goes to that provider. Use the local model or your own computer if it must stay in the house.
- **A model that makes mistakes.** It can misunderstand you and switch the wrong thing. Do not share locks and alarms with assistants in Home Assistant unless you accept that.
- **Wake words.** Anyone in the room can use them. Teaching stores the order of the sounds, not a recording, and does not recognise people.
- **Someone holding the card.** It is not encrypted. Stored passwords are encrypted, so the card alone does not give them away. Your files, the apps' own data and the settings files in which some apps keep their passwords are readable.
- **Someone holding the board and the card.** The board unlocks its passwords by itself when it starts.
- **Someone holding a backup.** Backups contain passwords in plain text, because they must work on another board. Only root can read them on the server. Protect the drive they are on.
- **A backup from someone else.** Restoring trusts what is in it. Restore only your own.
- **Home Assistant.** It manages containers, so it runs as root without the sandbox of the other apps, and so do the apps you install in it. Install only what you trust.
- **Plain HTTP on your own network.** `http://nuvora.local` is not encrypted. Someone on the same network could read your password. Use the internal certificate on the Sites page or Tailscale if you do not trust the network.
- **Apps before you set them up.** Jellyfin, Immich, Home Assistant, Audiobookshelf and n8n get their owner account while they are installed. A few others let the first visitor create it and say so on their page. Open those right after installing.
- **NFS.** It has no password and no encryption. Use it only in a network you trust.
- **The other computer of a remote drive.** Whoever controls it can read and change what you keep there. With SFTP, every account and system service on this server can use the folder; apps only see it if you show it in the media library.
- **An app reading the shared media library.** Apps that use media can change files there.
- **Weaknesses in Rockchip's closed parts:** the first bootloader stage, trusted firmware and the NPU runtime.
- **The old kernel.** The NPU and video need Radxa's 6.1.84. It gets fixes later than Debian's kernel. Do not forward the dashboard or SSH to the internet.

## Review before release

Checked by automated tests: unreleased, altered, older and wrong-board updates are refused; ZIP and path tricks cannot leave the file area; Caddy configuration cannot be injected; container images cannot write outside their folder through links; a read-only account cannot change or read administrative data; an assistant token cannot use the rest of the API; deleted sessions and tokens stop working at once; camera addresses cannot start programs and never show their passwords.

Not done: an outside review and a test from the internet side.

## Reporting a weakness

Open a private security advisory in the repository. Do not put details in a public issue.
