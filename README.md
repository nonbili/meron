<h1 align="center">Meron</h1>
<div align="center">
  <p>Messages that spark joy</p>
  <img src="desktop/build/appicon.png" width="128" alt="Meron">
</div>

Meron is a fast and secure email app with kanban boards and a chat-style view, and your Telegram, Signal and Matrix chats next to your mail.

Install from Microsoft Store, Flathub, Snap Store, Google Play, App Store, F-Droid, or download installers from GitHub.

[<img src="https://img.shields.io/badge/Microsoft%20Store-15508c.svg?style=for-the-badge&logo=data:image/svg%2bxml;base64,PHN2ZyBlbmFibGUtYmFja2dyb3VuZD0ibmV3IDAgMCAyNDk5LjYgMjUwMCIgdmlld0JveD0iMCAwIDI0OTkuNiAyNTAwIiB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciPjxwYXRoIGQ9Im0xMTg3LjkgMTE4Ny45aC0xMTg3Ljl2LTExODcuOWgxMTg3Ljl6IiBmaWxsPSIjZjI1MDIyIi8+PHBhdGggZD0ibTI0OTkuNiAxMTg3LjloLTExODh2LTExODcuOWgxMTg3Ljl2MTE4Ny45eiIgZmlsbD0iIzdmYmEwMCIvPjxwYXRoIGQ9Im0xMTg3LjkgMjUwMGgtMTE4Ny45di0xMTg3LjloMTE4Ny45eiIgZmlsbD0iIzAwYTRlZiIvPjxwYXRoIGQ9Im0yNDk5LjYgMjUwMGgtMTE4OHYtMTE4Ny45aDExODcuOXYxMTg3Ljl6IiBmaWxsPSIjZmJiOTAwIi8+PC9zdmc+Cg=="
      alt="Get it on Microsoft Store"
      height="50">](https://apps.microsoft.com/detail/9pcjrrdcwd7x)
[<img src="https://img.shields.io/badge/Flathub-000000?style=for-the-badge&logo=flathub"
      alt="Get it on Flathub"
      hspace="8"
      height="50">](https://flathub.org/apps/jp.nonbili.meron)
[<img src="https://img.shields.io/badge/Snap%20Store-252525?style=for-the-badge&logo=snapcraft"
      alt="Get it on Snap Store"
      height="50">](https://snapcraft.io/meron)
[<img src="https://img.shields.io/badge/App_Store-0D96F6?style=for-the-badge&logo=app-store&logoColor=white"
      alt="Get it on App Store"
      hspace="8"
      height="50">](https://apps.apple.com/us/app/meron-mail/id6782740236)
[<img src="https://img.shields.io/badge/Google_Play-01875f?style=for-the-badge&logo=google-play"
      alt="Get it on Google Play"
      height="50">](https://play.google.com/store/apps/details?id=jp.nonbili.meron)
[<img src="https://img.shields.io/badge/F--Droid-1976D2?style=for-the-badge&logo=fdroid&logoColor=white"
      alt="Get it on F-Droid"
      hspace="8"
      height="50">](https://f-droid.org/packages/jp.nonbili.meron)
[<img src="https://img.shields.io/badge/GitHub%20Releases-100000?style=for-the-badge&logo=github"
      alt="Get it on GitHub"
      hspace="8"
      height="50">](https://github.com/nonbili/meron/releases)

<details>
<summary>AppImage notes</summary>

The Linux AppImage and tarball use the system WebKit, so they need
`webkitgtk-6.0` installed (`libwebkitgtk-6.0-4` on Debian/Ubuntu,
`webkitgtk6.0` on Fedora, `webkitgtk-6.0` on Arch). They also need GTK 4.14
or newer and glibc 2.38 or newer, e.g. Debian 13, Ubuntu 24.04, Fedora 40 or
later; on older systems such as Debian 12, use the Flatpak or snap. The Flatpak
and snap bundle their own and need nothing extra.

The AppImage carries update information and ships an accompanying
`meron-linux-amd64.AppImage.zsync`, so AppImageUpdate, AppImageLauncher, AM and
similar tools can update it by downloading only the changed blocks. The in-app
updater works as well and always fetches the full image.

</details>

On GNOME, there is also [Meron GNOME](https://github.com/nonbili/meron-lab), a
native version built with GTK 4 and libadwaita on the same engine.

## Screenshots

| Unified inbox | Kanban board |
| --- | --- |
| ![Unified inbox](screenshots/unified-inbox.png) | ![Kanban board](screenshots/kanban-board.png) |

| Themes | Compose |
| --- | --- |
| ![Themes](screenshots/themes.png) | ![Compose](screenshots/compose.png) |

| OpenPGP | Calendar |
| --- | --- |
| ![OpenPGP](screenshots/openpgp.png) | ![Calendar](screenshots/calendar.png) |

## Features

- Unified inbox, kanban boards and chat-style mail
- [Telegram, Signal and Matrix chats](https://meron.im/docs/chat-accounts) next to your mail, on boards and in smart folders
- Tags that sync as IMAP keywords, with tag columns
- Smart folders that merge folders across accounts, including saved searches
- [Rules](https://meron.im/docs/mail-rules) that tag, mark read, star, archive, move or trash matching mail after arrival, reading, or a chosen message age
- IMAP/SMTP email and RSS/Atom feeds ([Exchange via DavMail](https://meron.im/docs/exchange-davmail))
- Threaded conversations with rich-text composing and media galleries
- Built-in calendar, tasks and contacts
- Send later, reminders and muted conversations
- Easy setup with OAuth or automatic mailbox discovery
- End-to-end OpenPGP encryption with automatic WKD and keyserver lookup
- Encrypted local storage with credentials kept in the OS keyring
- Optional local desktop MCP access for AI clients, with per-client account permissions
- Themes and 20+ languages
- A [web version](docs/web.md) to host for yourself, and a [server](server/README.md) for many people that the Android and desktop apps can connect to

## Architecture

| Component | Stack | Location |
| --- | --- | --- |
| Core engine | Rust | [`meron-core/`](meron-core/) |
| Desktop app | Go + Wails | [`desktop/`](desktop/) |
| Desktop UI | React + TypeScript + Tailwind | [`desktop/frontend/`](desktop/frontend/) |
| Mobile apps | Kotlin Multiplatform (Android/iOS) | [`mobile/`](mobile/) |

The Rust core runs as a sidecar process on desktop (driven over JSON-lines
stdio) and is linked directly into the mobile apps over FFI/JNI. This keeps all
mail, feed, and storage logic in one place across every platform.

## Development

See [CONTRIBUTING.md](CONTRIBUTING.md) for prerequisites and instructions on
building, testing, and translating Meron.

## License

Meron is licensed under the [GNU Affero General Public License v3.0](LICENSE).

Copyright © 2026 Nonbili Inc.

---

<p align="center">The one-in-a-melon open source and cross-platform email client.</p>
