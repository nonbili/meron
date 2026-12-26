# meron-server

A gateway that serves Meron's web app, and the Android and desktop apps, to
many users. Each user's mail runs in a `meron-core` worker of their own,
started on demand and closed once idle, on an encrypted store the gateway
keeps for them.

- [Run it](#run-it)
- [Users](#users)
- [Mailboxes](#mailboxes)
- [Settings](#settings)
- [How it works](#how-it-works)
- [AI assistants](#ai-assistants)
- [The API for apps](#the-api-for-apps)
- [Not yet](#not-yet)

## Run it

### On your machine, to try it

```sh
cd ../meron-core && cargo build --release && cd ../server
MERON_SERVER_DATA=/tmp/meron-server \
MERON_SERVER_CORE=$PWD/../meron-core/target/release/meron-core \
MERON_SERVER_IMAP=127.0.0.1:3143:none \
MERON_SERVER_SMTP=127.0.0.1:3587:none \
MERON_SERVER_INSECURE_COOKIES=1 \
go run .
```

`go test .` runs the worker tests against
`../meron-core/target/release/meron-core` when it is built, and skips them
otherwise. `MERON_TEST_CORE` names another core, which must be there: CI sets
it, so there they never pass by being skipped.

### As a service

`deploy/meron-server.service` is a systemd unit that runs the gateway as a
system user of its own (`meron`):

- its data in `/var/lib/meron-server`, its cache in memory under
  `/run/meron-server`;
- the rest of the system read-only to it, no capabilities, and only the
  system calls a service makes (and Landlock's, for the workers' sandbox);
- no core dumps, and limits on memory and tasks.

Its comments say how to install it, and how to keep the master key out of the
data folder with `LoadCredential`.

### In a container

For convenience rather than more safety: the unit already confines the
gateway as much, and in either the workers' sandbox is what keeps users apart.
`deploy/Dockerfile` builds an image of the gateway, the worker and the web
app, from the repository's root:

```sh
docker build -f server/deploy/Dockerfile -t meron-server .
```

Releases publish it as `ghcr.io/nonbili/meron-server`, for amd64 and arm64:
`0.6.0` is one release, `0.6` the newest of the 0.6 ones. The first two numbers
are those of the Meron app whose core and web app it carries. There is no
`latest`: move to a new minor when you are ready to. To check that an image was
built by this repository:

```sh
gh attestation verify oci://ghcr.io/nonbili/meron-server:0.6 --repo nonbili/meron
```

`scripts/check-server-image.sh meron-server` runs an image as `compose.yaml`
does, against a throwaway mail server, and has two users write to each other.

`deploy/compose.yaml` runs it as a user of its own with no capabilities, a
read-only root, the data and the master key in two volumes, the cache in
memory, and the unit's limits. Its comments say how to set it up and run the
admin commands. It needs Docker 28 or later, or Podman: older Docker lets
other machines on the LAN reach a port published on 127.0.0.1, and before 23
blocks the workers' sandbox.

### Before others use it

- Serve it over HTTPS: behind a reverse proxy (name it in
  `MERON_SERVER_TRUSTED_PROXIES`), or with `MERON_SERVER_TLS_CERT` and
  `MERON_SERVER_TLS_KEY`. Listening beyond the machine in plain HTTP, it
  starts with a warning.
- Back up the data folder and the master key apart. The data is of no use
  without the key, and whoever holds both can read the copies of mailbox
  passwords kept for push. Lose the key, and every user's store and vault is
  lost with it.
- The gateway won't start with a master key other users of the machine can
  read, nor on users' data without the key it was made with.
- Open to people you don't know, set `MERON_SERVER_WORKER_SANDBOX=required`:
  the gateway then won't start where [the worker sandbox](#the-worker-sandbox)
  isn't whole.

### Back up, restore and upgrade

Mail stays on its mail server. What only the gateway has: mailboxes users
added, their settings, notes, tasks and smart folders, mail waiting to be sent later,
and the passwords of `local` users. Back up with the gateway stopped, so that no file is copied
half written, and keep the key's copy somewhere else than the data's.

As a service, with the key in `/etc/meron-server`:

```sh
sudo systemctl stop meron-server
sudo tar -C /var/lib/meron-server -czf meron-data.tgz .
sudo cp -p /etc/meron-server/master.key /somewhere/else/
sudo systemctl start meron-server
```

With the key still in the data folder, leave it out of the data's copy
(`--exclude=./master.key`) and copy it apart.

With Compose, in the folder of `compose.yaml`:

```sh
docker compose stop
docker compose run --rm -T --entrypoint tar meron-server -C /data -cz . > meron-data.tgz
docker compose run --rm -T --entrypoint tar meron-server -C /key -cz . > meron-key.tgz
docker compose start
```

**To restore**, put both back before the gateway starts, into empty folders or
volumes: over what is there, files made since the backup would stay. As a
service, unpack the data into an empty `/var/lib/meron-server` owned by the
service's user (`chown -R meron:meron`), and put the key back with mode 0600.
With Compose, on a new machine, or once `docker compose down -v` has deleted
both volumes:

```sh
docker compose run --rm -T --entrypoint tar meron-server -C /data -xz < meron-data.tgz
docker compose run --rm -T --entrypoint tar meron-server -C /key -xz < meron-key.tgz
docker compose up -d
```

Sessions come back with the data, so those signed in at the time of the backup
still are.

**To upgrade**, back up, then install the new `meron-server`, `meron-core` and
web app together and restart, or `docker compose pull && docker compose up -d`.
Users' stores are upgraded as each is next opened.

**To go back to an earlier release**, restore the backup made before the
upgrade: an earlier gateway refuses data of a newer format, and an earlier core
a store a newer one has upgraded.

**A lost master key** can't be replaced: nobody can open the data without it.
Move the data folder away and start afresh. Users who sign in with their mailbox
sign in as before and find their mail, but add their other mailboxes again;
`local` users are created again.

## Users

How users sign in is `MERON_SERVER_SIGNIN`:

- `imap` (default): with the address and password of their mailbox on
  `MERON_SERVER_IMAP`. The gateway checks them against that server, and the
  mailbox becomes their first account, which they can't remove.
- `local`: with a user name and password of the gateway's own, which the
  administrator creates. They start with no mailbox: every one is one they
  add, and they may remove any.

The administrator's commands take the same `MERON_SERVER_DATA` and
`MERON_SERVER_MASTER_KEY` as the gateway, and nothing else; passwords on
stdin, at least 12 characters:

```sh
echo 'their password' | MERON_SERVER_DATA=/tmp/meron-server go run . adduser ada
```

- `adduser <name>`: creates a user of the gateway's own (`local`).
- `passwd <name>`: gives them a new password. Every device, browser and AI
  assistant of theirs is signed out, and what was sealed under the old password or kept
  for those devices goes (the vault, the copy for background work, push
  registrations), so the mailboxes they added ask to be reconnected.
- `deluser <name or id>`: removes a user, of the gateway's own or one who
  signs in with a mailbox (by its address), and everything the gateway keeps
  for them. A name that leads to two users (a user name and a mailbox's
  address alike, or a user name that is another's id) is refused: give
  `id:<id>`. Cut short, run it again with the id. Their files in `sessions/`,
  `devices/` and `mcp/`, sealed under tokens only their browsers, devices and
  assistants hold,
  can't be told from others': each is deleted as it is next presented, or
  once it expires.
- `users`: lists each user's sign-in name, id, mailbox count and start date.

`passwd` and `deluser` change what a running gateway holds, so they refuse to
run while one runs on the data folder (it holds `.lock` there): stop it first.

Two more need no settings of their own: `version` says which release this is,
and `health` asks the gateway running with the same `MERON_SERVER_LISTEN`
whether it serves, for a container's health check. A monitor can ask
`GET /healthz` itself, which answers `ok` without a sign-in.

Sign-ins are limited per 15 minutes: 30 for a client (an IPv4 address or an
IPv6 /64), 10 of them as one name, and 300 for an IPv6 /48. After 50 failures
as one name from anywhere, each client has 3 more tries at it, and after 500
only browsers that last signed in with it may try, so that others' guesses
don't lock its user out of those.

Failed sign-ins are logged with the client's address and a tag of the name,
never the name itself.

## Mailboxes

Besides the one they may sign in with, users add mailboxes, from the web page
or an app (`account.addPassword`, which with an account's `id` reconnects it,
and `account.remove`). The gateway runs these itself, as workers refuse to: it
checks the password on the mail server, under the sign-in rate limits, and
restarts the user's worker and mail watch on the new list (a removed
mailbox's mail goes with it).

Where they may be is `MERON_SERVER_MAILBOX_HOSTS`:

- `configured` (default): on the administrator's servers only, as a webmail
  of one mail server has them.
- `any`: on whatever servers a user names, with the user name and the
  certificates they accepted (`account.probeCert` shows one), as the app on a
  phone reaches them. The account dialog autodiscovers servers from an
  address too.

A server a user names is reached on a public address only, checked as each
connection is made, by the gateway and workers alike, autodiscovery's HTTP
lookups included: the gateway is no way into its own network.
`MERON_SERVER_ALLOW_PRIVATE_HOSTS=1` lets users name one on it too (the
machine itself, its LAN), for testing or a mail server of one's own beside the
gateway. The configured servers are reached wherever they are. Proxies and
aliases' own SMTP servers stay refused.

RSS and Atom feeds are fetched under the same rule, whichever servers
mailboxes may be on. Any user can add feed accounts; they are kept in the
user's own store. The gateway has a worker of theirs fetch the feeds due, by
each account's sync interval, whether or not the user has Meron open, and
[pushes](#push) new items as it does new mail. That takes no mailbox password,
so none is kept for it: the worker is started without. With
`MERON_SERVER_BACKGROUND=off`, feeds are fetched only while an app is open.
Images in feed items are loaded by the app from the feed's site, not cached
here.

### Gmail and Outlook.com

With `MERON_SERVER_MAILBOX_HOSTS=any`, a mailbox at Gmail or Outlook.com is
added by signing in at Google or Microsoft (OAuth), with Meron's own sign-in
client: nothing to register.

1. `oauth.gmailBegin` or `oauth.outlookBegin` (with an account's `id`, to
   reconnect it) answers with the provider's page to open.
2. Once the user allows Meron there, the provider sends the browser on to
   `http://127.0.0.1:<port>/?state=..&code=..`, an address on the browser's
   own machine. An app may name one it listens on (`redirect_uri`); a web
   page has the user paste the address the browser ended up on.
3. `oauth.completeRedirect` with that `url` finishes it: the gateway, through
   the user's worker, swaps the code for tokens and adds the mailbox. The
   tokens are kept in the vault as a password is, and never answered with.

Workers renew the access token as it expires, and the gateway keeps the
renewed one for the next worker; the mail watch signs in with it (XOAUTH2).

## Settings

| Variable | |
| --- | --- |
| **Required** | |
| `MERON_SERVER_DATA` | User profiles, records and sessions; the master key too, unless set apart. |
| `MERON_SERVER_CORE` | The `meron-core` binary. |
| `MERON_SERVER_IMAP`, `MERON_SERVER_SMTP` | `host:port:security`, security `tls`, `starttls` or `none`. |
| **Storage** | |
| `MERON_SERVER_MASTER_KEY` | The master key's file, created on first start. Default `$MERON_SERVER_DATA/master.key`; keep it elsewhere so a backup of the data doesn't hold its key. Must not be readable by other users. |
| `MERON_SERVER_CACHE` | Users' mail images, attachments and uploads, emptied on every start, so none of it lands in a backup of the data. A folder of the gateway's own user, mode 0700. Default: a folder in `/dev/shm` (memory) on Linux, else in the temporary folder. |
| `MERON_SERVER_MEDIA_CAP` | Bytes per user, each, of cached mail images and attachments, of decrypted mail's, and of composer uploads (kept a day); in memory, this is memory. Default 104857600 (100 MiB). |
| `MERON_SERVER_CACHE_CAP` | Bytes of all users' caches together, checked every 10 s. Past it, the oldest cached images and attachments go, of whoever holds the most first; they are fetched again when needed. Files being attached may take half of it. At least twice `MERON_SERVER_MEDIA_CAP`. Default 805306368 (768 MiB), or three times `MERON_SERVER_MEDIA_CAP` if that is more. |
| **Users and mailboxes** | |
| `MERON_SERVER_SIGNIN` | `imap` (default) or `local`: see [Users](#users). |
| `MERON_SERVER_MAILBOX_HOSTS` | `configured` (default) or `any`: see [Mailboxes](#mailboxes). |
| `MERON_SERVER_MAX_MAILBOXES` | Mailboxes a user may have, the one they sign in with among them. Default 20. Lowered, it takes none away. |
| `MERON_SERVER_ALLOW_PRIVATE_HOSTS` | `1` lets a server or a feed a user names be on a private network: loopback, LAN, link-local addresses. |
| `MERON_SERVER_NAME` | What the apps call this server, `Studio mail` say, where a user doesn't name it themselves. Default: none, so they show its address. |
| **Network** | |
| `MERON_SERVER_LISTEN` | Default `127.0.0.1:8090`. |
| `MERON_SERVER_TLS_CERT`, `MERON_SERVER_TLS_KEY` | PEM files: set both and the gateway serves HTTPS itself, and tells browsers to come back only over HTTPS (HSTS, two years). |
| `MERON_SERVER_TRUSTED_PROXIES` | Reverse proxies (addresses or CIDRs, comma-separated) whose `X-Forwarded-For` names the client, for sign-in rate limits. |
| `MERON_SERVER_INSECURE_COOKIES` | `1` drops the cookie's Secure flag, for plain-HTTP development. |
| `MERON_SERVER_STATIC` | The built frontend, served to signed-in users. |
| **Workers and new mail** | |
| `MERON_SERVER_MAX_WORKERS` | Workers running at once. Default 64. With all running, idle ones make room for users waiting, then those at work for over 30 s; workers sending a message or an invitation reply are left alone, and at most half may be; one forwarding a message for a mail rule gets longer to finish. |
| `MERON_SERVER_WORKER_IDLE` | How long a worker waits for its user's next request. Default `30s`. |
| `MERON_SERVER_WORKER_MEMORY` | Bytes a worker may allocate (Linux): one that needs more ends, and its user's next request starts another. Default 1073741824 (1 GiB), at least 256 MiB; sending the most attachments a message takes (64 MiB) needs about 700 MiB. |
| `MERON_SERVER_WORKER_SANDBOX` | `on` (default), `required` or `off`: see [The worker sandbox](#the-worker-sandbox). |
| `MERON_SERVER_MAX_WATCHERS` | IMAP connections kept idling on INBOX, one per account of each user with a page open or a device registered for push. Default 1000; `0` leaves new mail to the page's polling. |
| `MERON_SERVER_BACKGROUND` | `on` (default) lets the gateway work for users while none of their sessions is around, to push new mail to their devices, send mail they scheduled and fetch their feeds; `off` does none of these, and as the gateway starts destroys every copy kept for it and every push registration: turned on again, devices register anew, and mail still waiting goes once its user signs in. Push needs `MERON_SERVER_MAX_WATCHERS` above 0. |
| `MERON_SERVER_CHAT` | `off` (default); `on` lets users add [chat accounts](#chat), Matrix ones for now. Whoever has the data folder and the master key can then read their chats, encrypted ones too. Turned off again, nothing connects to them, but they stay in the data folder. |
| `MERON_SERVER_MCP` | `on` (default) lets users give [AI assistants](#ai-assistants) access to their mail; `off` offers none, and answers nobody at `/mcp`. Access given before works again once it is back on. |
| `MERON_SERVER_PUSH_CONTACT` | A `mailto:` or `https:` URL push services may reach the administrator at, sent with each push. |

## How it works

### Workers

A user's requests run in a short-lived `meron-core` worker of their own
(`MERON_WORKER=1`), on a headers-only store under `users/<id>/core`,
encrypted with a key derived from the master key. Which commands a client may
have its worker run is the core's command manifest
(`meron-core/src/commands/manifest.rs`), from which `bun run
protocol:generate` writes the gateway's list (`commands_gen.go`).

New mail shows up because the gateway idles on each account's INBOX while a
page of the user's is open, and tells the page, which then syncs. The page
also asks for a sync every minute while it is shown, for servers without
IDLE.

### Send later

A message to send later waits in its user's store, attachments and all: 200
messages and 256 MiB a user at most. The gateway keeps when each user's next
one is due, and starts their worker for it then, signed in or not, across
restarts. For that it keeps a copy of their mailboxes' secrets, as for push,
from when the first message is scheduled until the last has gone.

Signing out doesn't take scheduled mail back; cancelling it does. A message
due while the gateway was down goes as it starts again. One that fails stays
in Scheduled, for the user to see when they next open the app: a connection
that failed is tried again, a password that was refused isn't.

### Chat

With `MERON_SERVER_CHAT=on` a user signs in to a chat service once, and has the
account wherever they use the gateway: its page, and the Android and desktop
apps. A service only tells what is new to who is connected, so each user with
chat accounts has a `meron-core` process of their own that stays
(`MERON_WORKER_CHAT=1`), from when the gateway starts and whether or not they
are signed in. It doesn't count towards `MERON_SERVER_MAX_WORKERS`, holds none
of the user's mailboxes' secrets, and has the workers' sandbox and
`MERON_SERVER_WORKER_MEMORY`. One that ends is started again.

- The accounts, their messages and attachments are in `users/<id>/core/chat`.
  The databases, which hold the sign-ins and the keys to encrypted chats, are
  encrypted with a key derived from the master key; attachments are not.
- Only Matrix is offered: Telegram's and Signal's libraries open connections of
  their own, which the sandbox doesn't let them. A homeserver on a private
  network needs `MERON_SERVER_ALLOW_PRIVATE_HOSTS=1`.
- New messages are [pushed](#push) to the user's Android devices, so nothing has
  to stay connected on the phone. That needs `MERON_SERVER_BACKGROUND`.

### Reminders

The gateway reminds users of their tasks and events, as the apps do of those
kept on a device: at the time, some minutes before an event, or at nine in the
morning. It keeps when each user's next is due in memory, and has their worker
plan them.

- A reminder goes to the user's devices and browsers registered for
  [push](#push) with `"reminders":true`, and as a `reminder.due` event to open
  apps that show reminders (`/api/events?reminders=1`), once each: both carry
  its `key`. The event has an `id` too: an app whose stream dropped names the
  last it got as it opens the next (`Last-Event-ID`), and is sent those since,
  up to a day's, that still stand.
- With neither around, it waits up to a day for one.
- Apps say which time zone their user is in as they open (`user.setTimeZone`,
  `{"time_zone":"Asia/Tokyo"}`), the last to say so having it. The user's
  worker runs in that zone, so a day in their tasks and calendar is a day
  where they are. Until an app has said, it is the server's. The names
  browsers still give some zones (`Asia/Calcutta`) are taken as today's; for
  other old names, install `tzdata-legacy` where the system has it apart
  (Debian 13, Ubuntu 24.04), as the container image does.

### What the gateway keeps

Everything is sealed with keys derived from the master key, some also with a
secret only the user holds:

| File | What | Opened with |
| --- | --- | --- |
| `users/<id>/user.json` | The user's record: their id, the mail accounts their store holds, and for `local` users a salted PBKDF2 hash of the password, and their time zone, as their apps last said | The master key |
| `signins/<key>` | Leads from a sign-in to a user, named by a keyed hash of the address or user name (which ignores case) | The master key |
| `sessions/`, `devices/`, `mcp/` | Each browser's, device's and AI assistant's session, with the password it signed in with, so a restart signs no one out | The master key and the session's token, which only the browser's cookie, the device or the assistant holds |
| `users/<id>/mcp.json` | The AI assistants the user gave access, and what each may do; no credential | The master key |
| `users/<id>/vault.json` | The passwords and OAuth tokens of the mailboxes the user added | The master key and the password the user signs in with |
| `users/<id>/background.json` | A copy of the mailboxes' secrets, for push and [mail to send later](#send-later) while no session is around: written as a device registers or a message is scheduled, and as the user signs in or changes mailboxes; destroyed once their last device is gone and no mail waits | The master key alone |
| `users/<id>/outbox.json` | When the user's next message to send later is due; the messages are in their store | The master key |
| `users/<id>/feeds.json` | When the user's feeds are to be fetched next, for a user with any; the feeds are in their store | The master key |

Beside them, `format` holds the version of all this, in the clear. The gateway
and the administrator's commands refuse a folder of a newer version than they
know, before they open anything in it: an older gateway would drop what it
can't read. `testdata` has a folder of each version, which the tests open.

So the disk alone, master key and all, opens no session and no vault. A user
who signs in with a mailbox loses the vault once that mailbox's password
changes on the mail server, and the mailboxes they added ask to be
reconnected. New users get a random id; users from before records existed
keep the id their folder is named by.

### The worker sandbox

On Linux each worker sandboxes itself with Landlock and a system call filter
(seccomp) before it reads any mail, and gives up every file but:

- its user's store (`users/<id>/core`, not the gateway's records beside it)
  and cache, its temporary files among them;
- what any program reads: its libraries, and of `/etc` only what name lookups
  and time zones need (a `/etc/resolv.conf` replaced while a worker runs is
  read by the next one).

It also gives up changing files' permissions and owners, opening connections,
starting processes, and signalling or otherwise touching other processes. The
gateway connects for it: a server on a private network only where you allow it,
checked in the gateway, on the address
each connection goes to.

So a worker taken over by a crafted message reaches no other user's data, nor
the master key or TLS key, nor your network. A worker refuses to start if a key
or the data is kept where its rules would let it read them.

With `MERON_SERVER_WORKER_SANDBOX=off` workers run without it, where it gets
in the way. On a kernel without Landlock or such filters they run without them
and say so; with `required` the gateway doesn't start there, nor on a kernel
before Linux 6.2, whose Landlock lets a worker truncate files elsewhere.

Workers also give way to the gateway for the processor, and are ended before it
when memory runs out. A worker that grows by accident, on a message it can't
cope with, ends at `MERON_SERVER_WORKER_MEMORY`. One taken over can take more
than that, up to the service's own limits (`MemoryMax`, `mem_limit`): files it
has deleted but holds open aren't counted.

## AI assistants

Users give AI assistants, and other MCP clients, access to their mail in
Settings → Advanced → MCP access, on the web page or in the desktop app with
the server's profile open. Each gets a credential of its own, and the
accounts and permissions the user chose: reading, and if turned on organizing,
drafts, sending and permanent deletion.

- The endpoint is `/mcp`: MCP's Streamable HTTP, stateless, answered in JSON,
  with the credential as `Authorization: Bearer <credential>`. There is no
  OAuth sign-in, so a client must let its user set that header. Requests from
  web pages (with an `Origin`) are refused.
- Files to attach to a draft are sent to `/mcp/uploads/<id>`, a one-time URL
  the assistant gets from `create_upload`, without the credential. A proxy must
  pass it on like `/mcp`, and take bodies of up to 50 MB there. The files count
  among the user's composer uploads.
- The tools and their behavior are the desktop app's, as [docs/mcp.md](../docs/mcp.md)
  describes them, but `open_message` and those that manage accounts, settings
  and mail rules: these aren't offered.
- A message to send, or messages to delete for good, wait five minutes for the
  user's approval in an open web page or desktop app, unless they let the
  assistant act without asking. An assistant can't approve: its credential
  is good at `/mcp` only. Restarting the gateway forgets what waits, and
  the outcomes it keeps for an hour.
- A credential works whether or not the user is signed in anywhere. It ends
  once revoked or replaced, after 60 days unused, a year after it was made,
  or with the password its user had then; Settings says which no longer
  work.
- The gateway keeps no credential, and can sign in to mail for an assistant
  only while handling its request or one it had approved: what it signs in
  with is sealed under the credential ([What the gateway keeps](#what-the-gateway-keeps)).

## The API for apps

### Finding the server

Native clients (the Android, desktop and GNOME apps, in the works) start at
`GET /api/info`, which needs no sign-in:

```json
{"server": "meron", "api": 1, "name": "..", "sign_in": "imap", "mailbox_hosts": "configured", "commands": [".."]}
```

- `name`: what apps label it with (`MERON_SERVER_NAME`), left out when unset;
- `sign_in`: `imap` or `local`, so the app asks for an email address or a
  user name;
- `mailbox_hosts`: `configured` or `any`, so the app asks for a mailbox's
  servers or only its address;
- `commands`: every method `/api/call` takes here, for the app to offer what
  it can do on this gateway whatever release it was built against;
- `push`, where the gateway offers it: see [Push](#push).

### Signing in

An app signs in at `POST /api/sign-in` with
`{"name":..,"password":..,"device":"Ada's phone"}`, under the web form's
rate limits, and gets `{"token":..,"name":..}`. It sends the token as
`Authorization: Bearer <token>` on `/api/call`, `/api/events`, `/media/` and
`/composer/upload`, and gives it up at `POST /api/sign-out`.

A device's session lasts 60 days unused, and a year at most. A request with a
bearer token is the device's whatever cookie it carries, so the checks a
cookie needs against other sites' pages don't apply to it: no page can have a
browser send that header to another site without the gateway's leave, which
it never gives.

### Push

With push, an app on a device hears of new mail without a service of its own
running, and so does a browser with no page of the gateway's open. Where the
gateway offers it, `/api/info` carries
`"push":{"vapid_key":..,"encoding":"aes128gcm"}`.

- The app registers a Web Push subscription, from a UnifiedPush distributor
  say, with `push.register`
  (`{"endpoint":..,"p256dh":..,"auth":..}`, the keys base64url, the endpoint
  HTTPS and on a public address unless `MERON_SERVER_ALLOW_PRIVATE_HOSTS=1`),
  and drops it with `push.unregister` or by signing out. The Android app, all
  but F-Droid's build, on a phone with Play services and no distributor, has
  one of its own that subscribes through FCM's Web Push endpoint
  (`fcm.googleapis.com`): nothing to set up here.
- The web page registers the browser's own push subscription the same way,
  once the user turns on "Notify when no tab is open" in its settings. While
  it is registered, the browser's session is kept signed in however long it
  goes unused (to the 30-day end of its life), so the pushes don't stop with
  the tab closed for a night; signing out, or turning the setting off, ends
  both. Its service worker (`meron-sw.js`) shows the pushes, and also the new
  mail an open page hears while the setting is off.
- A subscription is the browser's or the app's, not a user's: registered
  again, by another user signing in on the same browser say, it is dropped
  from whoever had it.
- While any of a user's devices is registered, the gateway idles on each of
  their mailboxes' INBOX, across restarts and whether or not any session of
  theirs is around, polling every 5 minutes those it can't (over 5 mailboxes,
  or a server without IDLE). When mail arrives, and as each connection starts
  so mail that came meanwhile isn't missed, it has the user's worker sync.
- It pushes the worker's `mail.newMessages` to each device:
  `{"v":1,"event":"mail.newMessages","user":..,"detail":{..}}` (`user`
  the user's id, for a browser to show only its user's), with sender, subject
  and previews shortened to fit; none for an account whose notifications
  the user muted. Each push is encrypted to the device's key
  (RFC 8291), so the push service can't read it, and signed with the
  gateway's VAPID key (RFC 8292), derived from the master key. A device also
  streaming events tells the two apart by account and uid.
- [Chat](#chat) messages go to the devices that register with `"chats":true`, in
  order: `chat.arrived` with the chat, sender and text, and `chat.settled` once
  it was read or deleted, for its notification to go. None are pushed in the
  user's quiet hours.
- A push service that no longer knows a subscription has it dropped. One
  that can't take a push now (unreachable, busy, 5xx, or ntfy's 507 before
  its app has subscribed) gets it again after 5 s, 30 s and 2 min, or the
  longer `Retry-After` it gives, up to 10 min.

## Not yet

- Notifications of chat messages in browsers, and Telegram and Signal.
- Encrypting cached attachments: they are kept in the clear, in the cache.
