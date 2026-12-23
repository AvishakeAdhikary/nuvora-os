# Security

## What protects the server

| Area | Rule |
|---|---|
| Accounts | No default password. The first account needs a random code that is only on the card. Passwords are stored with Argon2id |
| Sessions | Random tokens, stored hashed. The cookie is HttpOnly and SameSite. Changes need a request from the dashboard itself |
| Guessing | Attempts are limited per address and per account |
| SSH | Keys only. No root login |
| Firewall | Dashboard, SSH and app ports answer private networks only. An app's port opens when the app is on |
| Core | The web service runs without rights. A small root helper accepts a fixed list of typed requests from it, never a command |
| Apps | One account each, a read-only system, a memory limit, no new rights and a system-call filter. Images and archives are pinned by SHA-256 |
| Updates | Signed with Ed25519, for this board only, never older than the running version, and read back after writing |
| Secrets | Generated on the server. The dashboard shows them on request, and each request is logged. The report for bug reports removes addresses and secrets |
| Terminal | Off by default. Asks for the password every time |

## What it does not protect against

- **Someone holding the card.** It is not encrypted. Passwords for apps are files that only root can read, not encrypted files.
- **Plain HTTP on your own network.** `http://nuvora.local` is not encrypted. Someone on the same network could read your password. Use the internal certificate on the Sites page or Tailscale if you do not trust the network.
- **Apps before you set them up.** Jellyfin, Immich, Home Assistant and some others let the first visitor create the owner account. Open them right after installing.
- **An app reading the shared media library.** Apps that use media can change files there.
- **Weaknesses in Rockchip's closed parts:** the first bootloader stage, trusted firmware and the NPU runtime.
- **The old kernel.** The NPU and video need Radxa's 6.1.84. It gets fixes later than Debian's kernel. Do not forward the dashboard or SSH to the internet.

## Review before release

Checked by automated tests: unsigned, altered, older and wrong-board updates are refused; ZIP and path tricks cannot leave the file area; Caddy configuration cannot be injected; container images cannot write outside their folder through links; a read-only account cannot change or read administrative data; an assistant token cannot use the rest of the API; deleted sessions and tokens stop working at once; camera addresses cannot start programs and never show their passwords.

Not done: an outside review and a test from the internet side.

## Reporting a weakness

Open a private security advisory in the repository. Do not put details in a public issue.
