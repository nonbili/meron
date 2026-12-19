# Web version

The web version serves Meron to your browser from a server you run for
yourself, behind one password.

Hosting Meron as webmail for many people is the job of
[`server/`](../server/README.md), which is experimental. Both are tracked in
[#252](https://github.com/nonbili/meron/issues/252).

## Download it

Each [release](https://github.com/nonbili/meron/releases/latest) has it for
Linux (`meron-web-linux-amd64.tar.gz`, `meron-web-linux-arm64.tar.gz`) and
macOS (`meron-web-darwin-amd64.tar.gz`, `meron-web-darwin-arm64.tar.gz`).
Each archive holds `meron-web` and `meron-core`; keep them in the same folder.

The macOS programs aren't notarized. If the archive was downloaded in a
browser, macOS refuses to open them until you clear the quarantine flag:

```sh
xattr -d com.apple.quarantine meron-web meron-core
```

## Build it

You need the same tools as for building the desktop app (see
[CONTRIBUTING.md](../CONTRIBUTING.md#prerequisites)). Then build the core and
the web version:

```sh
cargo build --release --manifest-path meron-core/Cargo.toml
bun run build:web
cp meron-core/target/release/meron-core web/build/bin/
```

This leaves two programs in `web/build/bin/`: `meron-web` and the core,
`meron-core`, which it finds next to itself.

## Run it

Set the password it asks for, at least 12 characters, then start it:

```sh
web/build/bin/meron-web --set-password
web/build/bin/meron-web
```

It listens on http://localhost:8080. Signing out, in Settings → General, ends
the session in that browser, all its tabs included. Messages being written are
saved to Drafts first. Setting a new password signs everyone out once it
restarts.

`WAILS_SERVER_PORT=8081` listens on another port.

Its accounts and mail live in `~/.config/meron-web` (on macOS,
`~/Library/Application Support/meron-web`), apart from the desktop app's.
Passwords and the key to the mail are kept in an encrypted file in there, as a
server has no keychain to unlock. Its key sits next to it, readable only by the
user it runs as: a copy of the mail or a backup alone can't be read, but anyone
who can read that whole folder can.

## Reach it from another computer

It only listens on the server itself. An SSH tunnel brings it to the computer
you're at, at http://localhost:8080 there:

```sh
ssh -N -L 8080:localhost:8080 you@your-server
```

Reached by a name rather than `localhost` or an IP address, directly or behind
a web server that adds HTTPS such as Caddy, tell Meron that address, or it
turns the requests away:

```sh
MERON_WEB_ORIGINS=https://mail.example.com web/build/bin/meron-web
```

Several addresses can be given, separated by commas.

## Run it as a public demo

Started with `MERON_WEB_DEMO_PASSWORD` set, it serves a demo that everyone
shares:

```sh
MERON_WEB_DEMO_PASSWORD=try-meron-demo web/build/bin/meron-web
```

That password, at least 12 characters, replaces the one set with
`--set-password`. The sign-in page shows it, and every start signs everyone
out. Accounts stay as the host set them up: nobody can add, remove or sign in
again to a mail, calendar or address book account, or restore a backup.

The demo at https://demo.meron.im runs this way, with its mail server, its
accounts and their mail: see [Meron Lab](https://github.com/nonbili/meron-lab/tree/main/demo).

## What's different from the desktop app

- **Notifications.** New mail and reminders show as browser notifications,
  once allowed in Settings → General. Browsers only offer them on `localhost`
  (as with the SSH tunnel) or over HTTPS. Each one shows in a single open tab;
  with no tab open, reminders wait until one is.
- **Signing in with Google or Microsoft.** After signing in, the browser goes
  to an address starting with `http://127.0.0.1`, which it can't open unless it
  runs on the server itself. Meron asks for that address to be pasted from the
  address bar.
- **Files.** Where the desktop app opens a file dialog, the browser shows its
  file chooser or downloads the file instead. Choosing a folder, for syncing
  between devices, isn't available.
- **No tray icon**, and no updates from within the app.
