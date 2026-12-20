# meron-server

**Experimental: try it with a few users you trust before anyone else.**
Through it the web app reads, searches and sends mail, with attachments both
ways (uploaded files are staged in the user's `outgoing/` folder; images and
attachments are served at `/media/`), and edits account settings. New mail
shows up because the page asks for a sync every minute while it is shown; no
worker watches a folder. Not yet: push for new mail, send later (the gateway
runs no scheduler, so the composer leaves it out), a separate origin for mail
content, and encrypting cached attachments. The frontend commands move into
the core's shared command layer (`meron-core/src/commands`) group by group.
Which of them a client may have its worker run is the core's command manifest
(`meron-core/src/commands/manifest.rs`), from which `bun run protocol:generate`
writes the gateway's list (`commands_gen.go`).

A gateway that serves Meron's web app to many users. Each user signs in with
the address and password of their mailbox on one IMAP server; the gateway
checks them against that server and keeps the password for the session: in
memory, and in `sessions/` so a restart of the gateway signs no one out,
sealed under a key derived from the master key and the session's token, which
only the browser's cookie holds. Their requests run in a short-lived
`meron-core` worker of their own (`MERON_WORKER=1`), started on demand and closed once idle, on a headers-only
store under `$MERON_SERVER_DATA/users/<id>/core`, encrypted with a key derived from
the master key (`MERON_SERVER_MASTER_KEY`).

Native clients (the Android, desktop and GNOME apps, in the works) start at
`GET /api/info`, which needs no sign-in: `{"server":"meron","api":1,
"name":"..","sign_in":"imap"|"local","mailbox_hosts":"configured"|"any","commands":[..]}`,
the API version, the name apps label it with (`MERON_SERVER_NAME`, left out
when unset), how users sign in (with an email address or a user name),
where their mailboxes may be (so the app asks for a mailbox's servers or only
its address), and every method `/api/call` takes here, for the app to offer
what it can do on this gateway whatever release it was built against.

An app then signs in at `POST /api/sign-in` with JSON,
`{"name":..,"password":..,"device":"Ada's phone"}` (the name an email address
or a user name, as `sign_in` says), under the web form's rate limits, and gets
`{"token":..,"name":..}`: a token for that device, which it sends as
`Authorization: Bearer <token>` on `/api/call`, `/api/events`, `/media/` and
`/composer/upload`, and gives up at `POST /api/sign-out`. A device's session is
kept as a browser's, sealed under its token, in `devices/`; it lasts 60 days
unused and a year at most. A request with a bearer token is the device's
whatever cookie it carries, so the checks against other sites' pages a cookie
needs don't apply to it: no page can have a browser send that header to
another site without the gateway's leave, which it never gives.

An app on a device can have new mail pushed to it, so it runs no service of
its own to hear of it. Where the gateway offers that, `/api/info` carries
`"push":{"vapid_key":..,"encoding":"aes128gcm"}`, and the app registers a Web
Push subscription, from a UnifiedPush distributor say (the Android app, all
but F-Droid's build, on a phone with Play services and no distributor, has one
of its own that subscribes through FCM's Web Push endpoint, `fcm.googleapis.com`,
which takes the gateway's VAPID signature: nothing to set up here), with
`push.register`
(`{"endpoint":..,"p256dh":..,"auth":..}`, the keys base64url; the endpoint
HTTPS, and on a public address unless `MERON_SERVER_ALLOW_PRIVATE_HOSTS=1`)
and drops it with `push.unregister`, or by signing out. While any of a user's
devices is registered, the gateway idles on each of their mailboxes' INBOX
(polling every 5 minutes those it can't: over 5 mailboxes, or on a server
without IDLE),
across restarts and whether or not any session of theirs is around; when mail
arrives, and as each connection starts, so mail that came while none was is
not missed, it has the user's worker sync, and pushes the worker's
`mail.newMessages` to each device (one streaming events too tells the two
apart by account and uid):
`{"v":1,"event":"mail.newMessages","detail":{..}}`, sender, subject and
previews (shortened to fit a push), encrypted to the device's key (RFC 8291),
so the push service can't read it, and signed with the gateway's VAPID key
(RFC 8292), derived from the master key. A push service that no longer knows
a subscription has it dropped; one that can't take a push now (unreachable,
busy, 5xx, or ntfy's 507 before its app has subscribed) gets it again after
5 s, 30 s and 2 min, or the longer `Retry-After` it gives (up to 10 min).

To sign in to mailboxes with no session around, the gateway keeps a copy of
the user's mailbox secrets for background work in `users/<id>/background.json`,
sealed under a key of the user's own, which is sealed under the master key:
unlike sessions and the vault, the data folder and the master key together
open it. It is written as a device registers, and again as the user signs in
or changes their mailboxes, and destroyed once their last device is gone.
`MERON_SERVER_BACKGROUND=off` turns this off, and destroys every copy and
registration as the gateway starts.

Each user has a record of the gateway's own (`users/<id>/user.json`, sealed
with a key derived from the master key): their id and the mail accounts their
store holds. A sign-in finds it through `signins/<key>`, named by a keyed hash
of the address. New users get a random id; users who signed in before records
existed keep the id their folder is named by.

With `MERON_SERVER_SIGNIN=local`, users sign in with a name and password of
the gateway's own instead, kept in their record as a salted PBKDF2 hash and
found through `signins/<key>` by the name, which ignores case. The
administrator creates them, the password on stdin (only the data folder and
master key settings are needed):

```sh
echo 'their password' | MERON_SERVER_DATA=/tmp/meron-server go run . adduser ada
```

Such a user starts with no mailbox: every one is one they add, and they may
remove any. A password the administrator gives is at least 12 characters.

The administrator's other commands, with the same settings:

- `passwd <name>`, the new password on stdin: signs out every device and
  browser of theirs, and drops what was sealed under the old password or kept
  for those devices (the vault, the copy for background work, push
  registrations), so mailboxes they added ask to be reconnected.
- `deluser <name or id>`: removes a user, of the gateway's own or one who
  signs in with a mailbox (by its address), and everything the gateway keeps
  for them. A name that leads to two users (a user name and a mailbox's
  address alike, or a user name that is another's id) is refused: give
  `id:<id>`. Cut short, it is run again with the id. Their sessions' and
  devices' files in `sessions/` and `devices/`, sealed under tokens only those
  browsers and devices hold, can't be told from others': each is deleted as
  it is next presented, or once it expires.
- `users`: lists each user's sign-in name, id, mailbox count and start date.

`passwd` and `deluser` change what a running gateway holds, so they refuse to
run while one runs on the data folder (it holds `.lock` there): stop it first.

A user holds the mailbox they sign in with, if they sign in with one, and any
others they add from the app (`account.addPassword`, which with an account's
`id` reconnects it, with a new password or on other servers, and
`account.remove`). By default mailboxes are on the administrator's servers
only, as a webmail of one mail server has them; with
`MERON_SERVER_MAILBOX_HOSTS=any`, on whatever servers a user names, with the
user name and the certificates they accepted (`account.probeCert` shows one),
as the app on a phone reaches them. A server a user names is then reached on
a public address only, checked as each connection is made, by the gateway and
by workers alike: the gateway is no way into its own network. With
`MERON_SERVER_ALLOW_PRIVATE_HOSTS=1` users may name a server on it too (the
machine itself, its LAN), for testing or a mail server of one's own beside the
gateway; the configured servers are reached wherever they are. In this mode
the account dialog autodiscovers servers from an address too, its HTTP
lookups under the same rule. Proxies and aliases' own SMTP servers stay
refused. The gateway runs these
commands itself, as workers refuse to: it checks the password on the mail server, under
the sign-in rate limits, and restarts the user's worker and mail watch on the
new list of accounts (a removed mailbox's mail goes with it). The passwords of
added mailboxes are kept in the user's vault (`users/<id>/vault.json`),
sealed under a key derived from the master key and the password the user signs
in with, which every session of theirs holds: like a stored session, the disk
gives none away, master key and all, without it. A user who signs in with a
mailbox loses the vault once that mailbox's password changes on the mail
server, and the added mailboxes ask to be reconnected; that mailbox itself
can't be removed. The web page doesn't offer adding mailboxes yet.

With `MERON_SERVER_MAILBOX_HOSTS=any`, a mailbox at Gmail or Outlook.com is
added by signing in at Google or Microsoft (OAuth), with Meron's own sign-in
client: nothing to register. `oauth.gmailBegin` or `oauth.outlookBegin` (with
an account's `id`, to reconnect it) answers with the provider's page to open;
once the user allows Meron there, the provider sends the browser on to
`http://127.0.0.1:<port>/?state=..&code=..`, an address on the browser's own
machine. An app may name one it listens on (`redirect_uri`); a web page has
the user paste the address the browser ended up on. `oauth.completeRedirect`
with that `url` finishes the sign-in: the gateway, through the user's worker,
swaps the code for tokens at the provider and adds the mailbox, its tokens
kept in the vault as a password is, never answered with. Workers renew the
access token as it expires, and the gateway keeps the renewed one for the next
worker; the mail watch signs in with it (XOAUTH2).

```sh
cd ../meron-core && cargo build --release && cd ../server
MERON_SERVER_DATA=/tmp/meron-server \
MERON_SERVER_CORE=$PWD/../meron-core/target/release/meron-core \
MERON_SERVER_IMAP=127.0.0.1:3143:none \
MERON_SERVER_SMTP=127.0.0.1:3587:none \
MERON_SERVER_INSECURE_COOKIES=1 \
go run .
```

To run it for others, run it as a service: `deploy/meron-server.service` is a
systemd unit for a system user of its own (`meron`), its data in
`/var/lib/meron-server` and its cache in memory under `/run/meron-server`,
with the rest of the system read-only to it, no capabilities, and the calls a
service makes (and Landlock's, for the workers' sandbox). Its comments say how
to install it, and how to keep the master key out of the data folder with
`LoadCredential`. Put it behind a reverse proxy that serves HTTPS (or set
`MERON_SERVER_TLS_CERT` and `MERON_SERVER_TLS_KEY`), and back up the data
folder and the master key apart: the data is of no use without the key, and
whoever holds both reads the copies of mailbox passwords kept for push.

| Variable | |
| --- | --- |
| `MERON_SERVER_DATA` | User profiles, records and sessions; the master key too unless set apart. Required. |
| `MERON_SERVER_MASTER_KEY` | The master key's file, created on first start. Default `$MERON_SERVER_DATA/master.key`; keep it elsewhere so a backup of the data doesn't hold its key. The gateway won't start with a key that other users of the machine may read. |
| `MERON_SERVER_CACHE` | Users' mail images, attachments and uploads, kept only while the gateway runs: emptied on every start, so none of it lands in a backup of the data. Must be a folder of the gateway's own user, mode 0700. Default: a folder in `/dev/shm` (memory) on Linux, else in the temporary folder (a fresh one if someone else took its name). |
| `MERON_SERVER_MEDIA_CAP` | Bytes per user of cached mail images and attachments, of decrypted mail's, and of composer uploads (kept a day), each; in memory, this is memory. Default 104857600 (100 MiB). |
| `MERON_SERVER_CORE` | The `meron-core` binary. Required. |
| `MERON_SERVER_IMAP`, `MERON_SERVER_SMTP` | `host:port:security`, security `tls`, `starttls` or `none`. Required. |
| `MERON_SERVER_MAILBOX_HOSTS` | Where users' mailboxes may be: `configured` (default), on `MERON_SERVER_IMAP` and `MERON_SERVER_SMTP` only; or `any`, on servers they name (see above). |
| `MERON_SERVER_ALLOW_PRIVATE_HOSTS` | `1` lets a server a user names be on a private network: loopback, LAN, link-local addresses. Off by default. |
| `MERON_SERVER_SIGNIN` | How users sign in: `imap` (default), with a mailbox on `MERON_SERVER_IMAP`, which becomes their first account; or `local`, with a user name and password of the gateway's own (see below). |
| `MERON_SERVER_LISTEN` | Default `127.0.0.1:8090`. Listening beyond the machine in plain HTTP, with no TLS and no trusted proxy, starts with a warning: passwords would cross the network readable. |
| `MERON_SERVER_NAME` | What the apps call this server, `Studio mail` say, where a user doesn't name it themselves. Default: none, so they show its address. |
| `MERON_SERVER_STATIC` | The built frontend, served to signed-in users. |
| `MERON_SERVER_MAX_WORKERS` | Workers running at once. Default 64. |
| `MERON_SERVER_MAX_WATCHERS` | IMAP connections kept idling on INBOX so open pages hear of new mail at once, one per account of each user with a page open or a device registered for push. Default 1000; `0` leaves new mail to the page's polling. |
| `MERON_SERVER_BACKGROUND` | `on` (default) lets the gateway work for users while none of their sessions is around, keeping a copy of their mailbox secrets the master key opens: pushing new mail to their devices (see above). `off` offers no push, and destroys every copy as the gateway starts. Needs `MERON_SERVER_MAX_WATCHERS` above 0. |
| `MERON_SERVER_PUSH_CONTACT` | A `mailto:` or `https:` URL push services may reach the administrator at, sent with each push. Optional. |
| `MERON_SERVER_WORKER_SANDBOX` | `on` (default) has each worker, on Linux, give up every file but its user's store (`users/<id>/core`, not the gateway's records beside it) and cache (its temporary files among them), and what any program reads (its libraries, and of `/etc` only what name lookups and time zones need; a `/etc/resolv.conf` replaced while a worker runs is read by the next one). Landlock leaves out changing a file's permissions and owner: a worker taken over could still change those of files the server's system user owns (not read them), which the unit in `deploy/` narrows by mounting all but the data and cache read-only, with Landlock: a worker taken over by a crafted message reaches no other user's data, nor the master key or TLS key, and refuses to start if a key or the data is kept where its rules would let it read. `off` runs workers without, where it gets in the way; on a kernel without Landlock they run without it and say so. |
| `MERON_SERVER_WORKER_IDLE` | How long a worker waits for its user's next request. Default `30s`. |
| `MERON_SERVER_TRUSTED_PROXIES` | Reverse proxies (addresses or CIDRs, comma-separated) whose `X-Forwarded-For` names the client, for sign-in rate limits. |
| `MERON_SERVER_TLS_CERT`, `MERON_SERVER_TLS_KEY` | PEM files: set both and the gateway serves HTTPS itself, without a reverse proxy in front, and tells browsers to come back only over HTTPS (HSTS, two years). |
| `MERON_SERVER_INSECURE_COOKIES` | `1` drops the cookie's Secure flag, for plain-HTTP development. |

`go test .` runs the worker tests against `../meron-core/target/release/meron-core`
when it is built, and skips them otherwise.
