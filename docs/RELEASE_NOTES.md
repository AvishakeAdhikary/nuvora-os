**Not yet tested on a real board.** See [Status](https://github.com/AvishakeAdhikary/nuvora-os/blob/main/docs/STATUS.md).

**After this update, sign in again over HTTPS.** Your browser will warn you until you install the certificate of your server. The first page explains how for each device. Scripts that use `http://` need the new address, or your permission on the Security page.

**New**

- **Accounts for the whole family.** Groups decide what each person can see and change, down to single apps. Existing accounts keep what they could do.
- **Passkeys and codes from an app.** Sign in by fingerprint, face or PIN, or add a second step to your password. A group can require it.
- **Encrypted connection.** The dashboard has its own certificate, made on your server.
- **Private files for everybody,** in the browser, over SFTP and as a network drive.
- **A terminal of one's own.** Owners control the server with it. Others, if allowed, get an account without administrator rights.
- **Sign-in in front of app pages.** Syncthing and AdGuard Home now open only after you sign in to the dashboard. You can switch this on or off for each app.
- **Your account page** with your sessions, tokens, passkeys and keys.

**Security**

- You get a message when a new browser signs in, and when somebody keeps guessing.
- Important changes ask again who you are if your last check is older than 15 minutes.
- The log of changes shows when somebody altered it.

**Fixed**

- On the very first start, the system could lose its data partition while it was growing to fill the card. **Write new cards with 0.5.0, not with 0.4.0.**
- Start messages no longer disturb the text screen.

**Good to know**

- Passkeys need a name such as `nuvora.local`. Over an IP address, use your password and a code.
- Version 0.4 knows none of this. If you go back to it, second steps and switched-off accounts do not count there.
- Private files are not in the app backups.

To install on a card, write the `.img.xz` file. A running server finds the `.update` file by itself on its Updates page.
