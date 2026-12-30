# Security

## What protects the server

| Area | Rule |
|---|---|
| Accounts | No default password. The first account needs a random code that is only on the card. Passwords are stored with Argon2id. What an account may do comes from its groups, down to single apps. Everything that is not allowed is refused: a test goes through every address of the API and fails if one has no permission |
| Sessions | Random tokens, stored hashed. The cookie is HttpOnly, SameSite and only sent over HTTPS. A session ends after 14 days without use and after 90 days at the latest, and an account has at most 20. Changes need a request from the dashboard itself |
| Encryption | The dashboard and its API answer only over HTTPS. Plain HTTP leads to the certificate and to HTTPS. The server makes its own certificate authority; its key never leaves the server and is stored encrypted. The authority is limited to the endings `.local`, `.lan`, `.internal` and `.home.arpa` and to private addresses, so it cannot be used to imitate other websites |
| Second step | Passkeys, or codes from an authenticator app with one-time backup codes. Each code works once. A group can require it for its members |
| Asking again | Accounts, erasing, updates, stored passwords and the terminal ask who you are if the last check is older than 15 minutes |
| Sign-ins | A message for each new browser. The Users page shows all sessions and can end them |
| Pages of apps | Syncthing and AdGuard Home open only after signing in to the dashboard, for accounts that may change them. Every app with a page can be set this way. The app never sees the session of the dashboard. If the dashboard does not run, these pages are closed |
| Private files | Each account has its own user in the system and a folder that other accounts and apps cannot open. SSH keys and the network drive have their own keys and passwords. Links in a private folder are not followed |
| Log of changes | Who changed what, from where. Each entry has a checksum that builds on the one before, and the root helper keeps a copy of the newest checksum every hour. Changed or missing entries become an alert |
| Guessing | Attempts are limited per address and per account. The owner gets a message when an account sees many wrong passwords, or wrong codes after the right password |
| Connections | One address gets at most 64 at a time, and an unfinished request is closed after 30 seconds, so a single device cannot keep others out. Many devices together still can |
| Tokens | For scripts and assistants, stored hashed, with a purpose and an end date. A token can never do more than its owner, and never manage accounts, tokens or stored passwords |
| SSH | Keys only. No root login |
| Firewall | Dashboard, SSH and app ports answer private networks only. An app's port opens when the app is on |
| Parts from others | Every test run checks the Rust crates and dashboard packages against the lists of known weaknesses, and fails if one has any |
| Core | The web service runs without rights. A small root helper accepts a fixed list of typed requests from it, never a command |
| Apps | One account each, a read-only system, a memory limit, no new rights and a system-call filter. Images and archives are pinned by SHA-256 |
| Your own containers | An image, a `docker run` command or a Compose file runs without Docker, as numbers that own nothing outside, with a system-call filter and no devices. Requests such as `--privileged` or access to folders of the system are left out, and the dashboard says so. Each app has its own network, from which the inner services of this server cannot be reached. Values that look like passwords are stored encrypted |
| AI on other machines | Off until you choose it. The dashboard says what is sent for each job and whether it leaves your house. Keys are stored encrypted and never given to the voice service. Your own wake words go only to another NuvoraOS in your network |
| Updates | Only files whose SHA-256 GitHub lists, over HTTPS, with a release of this project's repository; for this kind of machine only, never older than the running version, and read back after writing |
| Secrets | Generated on the server and stored encrypted (AES-256-GCM). The main key is locked to the serial number of the machine (on a PC the id of its mainboard) and a recovery key. The dashboard shows them on request, and each request is logged. The report for bug reports removes addresses and secrets |
| Agent | Off by default. Reaching every device, making automations, and starting or stopping apps are separate permissions, also off by default. Once a conversation has read a web page, those tools and all other tool servers are locked for it, because a page can carry instructions. Pages in your own network are never read. Keys are stored encrypted and never shown again |
| Configuration files | The editor in the dashboard opens only an app's own configuration, never follows links, and shows passwords and keys as hidden |
| Start on a PC | Secure Boot can stay on: loader and kernel are Debian's signed ones. It ends there: the initramfs, the settings of the loader and the system itself are not checked, so it does not protect against somebody with the drive in their hands |
| Installing on a drive | Owners only, after a fresh check of who they are. The name of the drive has to be typed, and a drive whose size changed since is refused |
| Remote drives | Passwords are stored encrypted, are on no command line, and are never sent to a server they were not made for. SMB is encrypted unless you allow otherwise. An SFTP server has to show the identity you confirmed. Nothing on a remote drive can run as a program here. The SFTP program runs as a user without rights |
| Disk memory | Encrypted with a random key for each start |
| Text screen and OLED | No rights of their own. The menu needs a sign-in and signs out after five minutes. The setup code is shown until the first account exists, because whoever sees the screen has the board |
| Terminal | Off by default. Owners get the administrator's command line, others with this permission their own account without rights, in a sandbox |

The way of a request:

```mermaid
flowchart TB
  R["Request"] --> T["HTTPS"] --> C["Limit of connections<br/>and attempts"] --> S["Session or token"] --> O["Sent by the dashboard<br/>itself, if it changes<br/>something by session"] --> P["Allowed for the<br/>groups of this person"] --> D["Fresh check, if<br/>dangerous"] --> K["Carried out,<br/>changes are logged"]
  T & C & S & O & P & D -.->|"if not"| X["Refused"]
```

## What it does not protect against

- **A cloud model for the agent.** What you say, and what its tools return, goes to that provider. Use the local model or your own computer if it must stay in the house.
- **A model that makes mistakes.** It can misunderstand you and switch the wrong thing. Do not share locks and alarms with assistants in Home Assistant unless you accept that.
- **AI jobs at a provider.** Whoever does the job hears the recording or sees the picture.
- **Images of others.** NuvoraOS keeps an own container apart from the system. It does not check what the program does with its data or in your network.
- **Wake words.** Anyone in the room can use them. Teaching stores the order of the sounds, not a recording, and does not recognise people.
- **Someone holding the card.** It is not encrypted. Stored passwords are encrypted, so the card alone does not give them away. Your files, the apps' own data and the settings files in which some apps keep their passwords are readable.
- **Someone holding the board and the card.** The board unlocks its passwords by itself when it starts.
- **Someone holding a backup.** Backups contain passwords in plain text, because they must work on another board. Only root can read them on the server. Protect the drive they are on.
- **A backup from someone else.** Restoring trusts what is in it. Restore only your own.
- **Home Assistant.** It manages containers, so it runs as root without the sandbox of the other apps, and so do the apps you install in it. Install only what you trust.
- **The first visit without the certificate.** Until you install it, the browser cannot tell your server from another one. Compare the fingerprint with the one on the screen of the server.
- **Tokens over plain HTTP.** Programs may only use this if you allow it on the Security page. Anyone on the network can then read the token.
- **Apps without the dashboard's sign-in.** Their pages use plain HTTP and their own login, unless you switch the sign-in on or use the Sites page. Phone and TV apps cannot pass the sign-in.
- **Administrators.** Owners of the server can read private files, because they control the system.
- **Somebody who becomes root.** They can change the log of changes together with its copy.
- **Going back to version 0.4.** It does not know second steps, switched-off accounts, groups or the sign-in for app pages. Accounts that are not in the Owner group can only look there. Everything applies again after the next update.
- **A wrong clock.** The board has no battery for its clock. Codes from an app work only once it has the time from the internet. Passkeys and backup codes do not need it.
- **Apps before you set them up.** Jellyfin, Immich, Home Assistant, Audiobookshelf and n8n get their owner account while they are installed. A few others let the first visitor create it and say so on their page. Open those right after installing.
- **NFS.** It has no password and no encryption. Use it only in a network you trust.
- **The other computer of a remote drive.** Whoever controls it can read and change what you keep there. With SFTP, every account and system service on this server can use the folder; apps only see it if you show it in the media library.
- **An app reading the shared media library.** Apps that use media can change files there.
- **Weaknesses in Rockchip's closed parts:** the first bootloader stage, trusted firmware and the NPU runtime.
- **NVIDIA's closed driver parts,** if you switch them on. They are checked against a fixed SHA-256, but nobody outside NVIDIA can read them. Secure Boot has to be off for this driver.
- **The old kernel of the ZERO 3E.** The NPU and video need Radxa's 6.1.84. It gets fixes later than Debian's kernel, which PCs use. Do not forward the dashboard or SSH to the internet.

## Review before release

Checked by automated tests: unreleased, altered, older and wrong-board updates are refused; ZIP and path tricks cannot leave the file area; Caddy configuration cannot be injected; container images cannot write outside their folder through links; each group is tried against every address; replayed codes, guessing, stolen sessions and requests from other sites are refused; private files stay private, also through links; an app behind the sign-in gets neither the session nor a made-up name; an assistant token cannot use the rest of the API; deleted sessions and tokens stop working at once; camera addresses cannot start programs and never show their passwords.

Not done: an outside review and a test from the internet side.

## Losing your second step

Use a backup code. If those are gone too, an owner can take the second step away on the Users page. If you are the only owner, make a new setup code with the card in another computer, as described in [TROUBLESHOOTING](TROUBLESHOOTING.md). Private files are not part of the app backups, so copy important ones somewhere else.

## Reporting a weakness

Open a private security advisory in the repository. Do not put details in a public issue.
