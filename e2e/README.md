# Browser tests

End-to-end tests of the web version (`web/`) in Playwright's WebKit, the engine
the desktop app runs on. A run starts a throwaway mail server (the same
docker-mailserver image as the Go integration tests, in Docker),
seeds it from `seed.ts`, starts `meron-web` on an empty profile, and connects it
to the server's `alice@mail.test` account.

## Run

```sh
bun run build:core          # once: the debug core the web server runs
bun run build:web           # after frontend or Go changes
cd e2e && bun install
bun run install-browsers    # once, on Ubuntu/Debian
bun run test
```

`bun run test:e2e` at the repository root builds the web version and runs them.

Playwright builds WebKit for Ubuntu. Elsewhere (Fedora, Arch, macOS), serve
the browser from Playwright's container instead and point the tests at it:

```sh
bun run browser-server      # in another terminal
PW_TEST_CONNECT_WS_ENDPOINT=ws://127.0.0.1:3333/ bun run test
```

The web version runs in other browsers too: `MERON_E2E_BROWSER=chromium` or
`firefox` picks one (both are in Playwright's container).

Each run cleans up its container, the app and its temporary profile. Set
`MERON_E2E_KEEP=1` to keep the profile, with the app's log, for debugging.

## Writing tests

- Give each test its own message in `seed.ts`: the app and mailbox are shared
  by the whole run, so a test must not depend on what another one did.
- Change settings through the backend (`invoke(page, 'app.prefsSet', …)`), then
  reload, rather than clicking through Settings.
- Use fictional people and addresses only.
