# Contributing to Meron

## Prerequisites

- [Go](https://go.dev) 1.26+
- [Rust](https://www.rust-lang.org) (with `cargo`)
- [Bun](https://bun.sh) 1.4.4+ for desktop frontend formatting and its pre-commit hook
- The [Wails v3 CLI](https://wails.io): `go install github.com/wailsapp/wails/v3/cmd/wails3@v3.1.0`
- `protoc`, the [Protocol Buffers](https://protobuf.dev/installation/) compiler, on your `PATH`
- SQLite, and on Linux: GTK 4 + WebKitGTK 6.0

Desktop builds use `desktop/Taskfile.yml` and `scripts/build-desktop.ts`.
`desktop/wails.json` is retained only as shared release/version metadata; it is
not a Wails v2 build configuration.

A [Nix shell](shell.nix) is provided with these dependencies:

```sh
nix-shell
```

The pre-commit hook formats staged files and checks translations. Turn it on
once, or run it by hand on what's staged:

```sh
bun run hooks:install
bun run hooks
```

## Develop

Build the Rust core (rebuilds automatically on change):

```sh
bun run dev:core      # cargo watch on meron-core
```

Run the desktop app in dev mode (Vite HMR for the frontend). The root command
enters [`desktop/`](desktop/) for you:

```sh
bun run dev           # wails3 dev
```

Try the app by hand on a local mail server with sample conversations (in
Docker; it prints the account to add in the app):

```sh
bun run dev:mail start    # also stop, reseed and clean
```

### Keychain prompts on macOS

The core keeps the store key and account passwords in the keychain, and macOS
lets a program into each item only once you allow it. `dev:core` and
`build:core` sign the debug core with a code-signing certificate from your
keychain so that "Always Allow" lasts across rebuilds; without one, macOS asks
again after every rebuild, once per item.

Any certificate works, including a self-signed one: in Keychain Access choose
Certificate Assistant → Create a Certificate…, name it `Meron Dev`, and pick
Identity Type "Self-Signed Root" and Certificate Type "Code Signing". Set
`MERON_CODESIGN_IDENTITY` to choose a certificate other than `Meron Dev` or an
Apple Development one. A throwaway profile can skip the keychain altogether
with `MERON_KEYRING=off`.

## Build

```sh
bun run build:core    # build the Rust core
bun run build         # build the desktop app
bun run build:release # full release build (scripts/build.sh)
bun run build:web     # web version (web/build/bin/meron-web)
```

### Web version

The app's code lives in `desktop/` as the `meron` package; `desktop/cmd/meron`
starts it as the desktop app and `web/` as the web version.

The web version serves Meron to a web browser instead of opening a window,
for using it on the go or where the app can't be installed. It finds the core
like the desktop app and listens on http://localhost:8080; `WAILS_SERVER_HOST`
and `WAILS_SERVER_PORT` change that. It keeps its accounts and mail in a
profile of its own (`meron-web`), so it can run next to the desktop app
without touching its data or its launcher entry.

It is for one person, who signs in with the password set by
`meron-web --set-password`. Wails's server lets its WebSockets skip the asset
middleware, so `web_sign_in.go` listens on the public address itself and passes
signed-in requests on to Wails on a private port. `MERON_WEB_ORIGINS` names the
addresses it's reached by. As a server has no keychain to unlock, it keeps its
secrets in the core's encrypted file keyring (`MERON_KEYRING=file`), unless
`MERON_KEYRING` says otherwise. [docs/web.md](docs/web.md) describes where it's
headed and how to try it.

Files go through the browser: where the app would show a file dialog, the
browser offers its file chooser or downloads the file instead. Choosing a
folder (for device sync) isn't available.

### Mac App Store

The store build is sandboxed, universal and signed differently from the DMG:
it ships the sidecar inside the bundle, drops the entitlements the store
rejects, and leaves updates to the store. The header comment in
`scripts/build-mas.sh` covers the required certificates and environment.

```sh
bun scripts/upload-mac-app-store.ts  # builds, then uploads
./scripts/build-mas.sh               # build only -> dist/Meron-mas.pkg
```

Building universal needs both Rust targets, so run it inside `nix-shell`
(which provides `rustup`); `MAS_ARCHS=arm64` opts out at the cost of Intel
support.

### App icon artwork

Every single-colour icon (the Linux and macOS tray icons, the Android
notification icon and themed launcher icon) is one vector glyph, the app icon's
envelope reduced to its outline. `scripts/icons/glyph.py` holds its geometry
and writes all of them; it needs Pillow:

```sh
bun run generate:glyph-icons
```

The dark and tinted iOS icons are derived from the full-colour artwork. After
changing `desktop/build/appicon.png` or the iOS `AppIcon.png`, regenerate them
with:

```sh
bun run generate:ios-icons
```

### Linux packaging

Package-managed builds should launch Meron with
`MERON_DISABLE_SELF_UPDATE=1`. This disables release polling and self-update
controls so updates remain owned by the package manager.

For standalone tarball and AppImage installations in a root-owned directory
(for example `/opt/meron`), the updater requests administrator authorization
through PolicyKit. This requires `pkexec` and a running desktop PolicyKit
authentication agent. Only the binary replacement runs as root; Meron restarts
as the original user. Cancelling authorization leaves the download available
for another attempt. No custom PolicyKit rules are needed.

## Google Calendar OAuth

Enable both the [CalDAV API](https://developers.google.com/workspace/calendar/caldav/v2/guide) and the [Google Calendar API](https://developers.google.com/workspace/calendar/api/v3/reference/calendarList/list) in the Google Cloud project that owns the OAuth client. Meron uses Calendar List for discovery and CalDAV for events, with the same Calendar OAuth scope. If the Calendar API is disabled, primary-only sync still works for accounts that have not yet synced secondary calendars.

## Testing

Run the full suite (Go, Rust, i18n, and frontend):

```sh
bun run test
```

Or individually:

```sh
bun run test:go
bun run test:rust
bun run test:frontend
bun run test:i18n
bun run test:integration   # tagged integration tests against a mail harness
```

## Protocol types

The shapes meron-core sends are Rust structs. Their TypeScript, Kotlin and Go
twins are generated, not written by hand:
[`desktop/frontend/src/generated/protocol.ts`](desktop/frontend/src/generated/protocol.ts),
[`mobile/shared/.../protocol/Protocol.kt`](mobile/shared/src/commonMain/kotlin/jp/nonbili/meron/shared/protocol/Protocol.kt)
and [`desktop/protocol_gen.go`](desktop/protocol_gen.go). Generating them takes
Cargo, Bun and gofmt.
To share a type, derive `schemars::JsonSchema` on it behind the `schema`
feature (see `MessageReply` in `meron-core/src/reply.rs`), list it in
[`meron-core/examples/protocol_schema.rs`](meron-core/examples/protocol_schema.rs),
and after any change to a listed type run:

```sh
bun run protocol:generate
```

The commands the core answers itself are listed in its command manifest,
[`meron-core/src/commands/manifest.rs`](meron-core/src/commands/manifest.rs):
each with whether the multi-user server lets a client run it, the params it
reads and the protocol type it answers with, once they are typed. Params are
structs in [`meron-core/src/commands/params.rs`](meron-core/src/commands/params.rs)
that the command takes in place of the request's JSON (`parse`): a field the
frontend may leave out has `#[serde(default)]`, or is an `Option`. A null, or
a value of the wrong type, counts as left out, as the commands read their JSON
before; except in the fields a params type lists in `Params::STRICT`, where
leaving it out would do something else (skip a check, delete a whole series),
so a wrong type is an error, and in `Params::NULLABLE`, where null is a value
of its own (an event's `alerts` reset to the default). A field the core needs
has no default in Kotlin, so a client has to say it, null included. A command you add to `meron-core/src/commands` goes in the
manifest too, then run the same script: it writes the frontends' command
names, params and result types
([`generated/commands.ts`](desktop/frontend/src/generated/commands.ts),
[`protocol/Commands.kt`](mobile/shared/src/commonMain/kotlin/jp/nonbili/meron/shared/protocol/Commands.kt)),
the desktop bridge's list it checks `coreCommands` against
([`desktop/commands_gen.go`](desktop/commands_gen.go)) and the server's
([`server/commands_gen.go`](server/commands_gen.go)).

A field is either always sent (null when it has no value) or skipped when it
has none (`skip_serializing_if`), never both: protocol types don't use
`Option<Option<T>>`. Mobile reads leniently: a field the core always sends but
left out takes its type's zero value in Kotlin, rather than losing the object.
A command you add, or whose answer you change, answers with such a struct,
built in the core, not with `json!` assembled by hand: the frontends decode
it with the generated type (`decodeProtocol` in Go and Kotlin, the type from
`generated/protocol` in TypeScript) instead of reading fields by name. Where
a frontend keeps a hand-written type of its own for a screen, convert from
the generated one, or check that the generated one still fits it (see
`ThreadCardFitsMessage` in `desktop/frontend/src/types.ts`). Commands that
still answer with untyped JSON move over when next changed.

CI fails when the generated files are out of date. The generator knows only
the shapes the protocol uses so far, and stops with an error on any other; teach
[`scripts/protocol/generate.ts`](scripts/protocol/generate.ts) the new shape
then.

## Localization

Translation catalogs live in [`locales/`](locales/). Validate and regenerate
generated message types with:

```sh
bun run i18n:validate
bun run i18n:generate
bun run test:i18n
```
