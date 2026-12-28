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
added, their settings, notes, tasks and smart folders, and the passwords of
`local` users. Back up with the gateway stopped, so that no file is copied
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
`local` users are created again, and `oidc` users add all their mailboxes
again.

## Users

How users sign in is `MERON_SERVER_SIGNIN`:

- `imap` (default): with the address and password of their mailbox on
  `MERON_SERVER_IMAP`. The gateway checks them against that server, and the
  mailbox becomes their first account, which they can't remove.
- `local`: with a user name and password of the gateway's own, which the
  administrator creates. They start with no mailbox: every one is one they
  add, and they may remove any.
- `oidc`: at an OpenID Connect provider of yours, such as Authentik, Keycloak
  or Supabase: see [Sign in with OpenID Connect](#sign-in-with-openid-connect).
  They start with no mailbox too.

The administrator's commands take the same `MERON_SERVER_DATA` and
`MERON_SERVER_MASTER_KEY` as the gateway, and nothing else; passwords on
stdin, at least 12 characters:

```sh
echo 'their password' | MERON_SERVER_DATA=/tmp/meron-server go run . adduser ada
```

- `adduser <name>`: creates a user of the gateway's own (`local`).
- `passwd <name>`: gives them a new password. Every device and browser of
  theirs is signed out, and what was sealed under the old password or kept
  for those devices goes (the vault, the copy for background work, push
  registrations), so the mailboxes they added ask to be reconnected.
- `deluser <name or id>`: removes a user, of the gateway's own or one who
  signs in with a mailbox (by its address), and everything the gateway keeps
  for them. A name that leads to two users (a user name and a mailbox's
  address alike, or a user name that is another's id) is refused: give
  `id:<id>`. Cut short, run it again with the id. Their files in `sessions/`
  and `devices/`, sealed under tokens only their browsers and devices hold,
  can't be told from others': each is deleted as it is next presented, or
  once it expires.
- `users`: lists each user's sign-in name, id, mailbox count and start date.
  Those who sign in at a provider are listed by the name it last gave; only
  their id removes them.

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

### Sign in with OpenID Connect

Register the gateway at the provider as a web application that uses the
authorization code flow, with the redirect URI
`https://mail.example.com/sign-in/oidc/callback` (your own address), then set:

```sh
MERON_SERVER_SIGNIN=oidc
MERON_SERVER_PUBLIC_URL=https://mail.example.com
MERON_SERVER_OIDC_ISSUER=https://id.example.com
MERON_SERVER_OIDC_CLIENT_ID=meron
MERON_SERVER_OIDC_CLIENT_SECRET=...
```

- The issuer is as the provider names itself in its
  `/.well-known/openid-configuration`, to the last slash. ID tokens must be
  signed with a key pair (RS256, ES256), not with the client's secret (HS256).
- **Everyone the provider lets sign in to this client gets a user here**, made
  on their first sign-in: limit who may at the provider.
- A user is known by the provider's subject for them, so a changed address
  keeps their mail. Another issuer makes everyone a new user.
- The gateway hears nothing of what happens at the provider later. One
  disabled there stays signed in here until their session ends: 12 hours
  unused, 30 days at most, and unused has no limit while the browser is
  registered for push. `deluser` ends it at once, with their data.
- Signing out here doesn't sign them out at the provider.
- The gateway never sees a password to seal their vault with, so whoever holds
  the data and the master key can open the mailbox passwords in it. With `imap`
  and `local` that is so only of users with push on.
- The Android and desktop apps can't sign in to such a gateway yet: only
  browsers can.
- Once run so, the data folder is refused by releases from before `oidc`.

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

### Shared mailboxes

With `MERON_SERVER_SHARING=on`, users share mailboxes they added with each
other (not the one they sign in with: its password is their sign-in). The
owner makes a link in the mailbox's settings, `/join/<token>`, good for one
person and seven days; whoever opens it signs in and confirms. Up to 5 people
can be in a mailbox, its owner and unused links included.

Each member's worker keeps its own copy of the mail, all of it, old mail
included. What one does with it reaches the others' pages at once. Members
read, sort, delete and send; the servers, the password, the folders, the
mail rules and who is in it stay the owner's. What members delete goes to
Trash, unless the owner lets them delete for good.

Members are never given the password: no answer has it, and only their
workers get it. To have it while the owner is away, the gateway keeps a shared
mailbox's password or tokens under the master key alone, no longer in the
owner's vault; it goes back there once the owner stops sharing. Removed
members lose the mailbox at once, and the copy of its mail at their next
worker's start.

Turned off again, no one new can be let in, and those in a mailbox stay until
its owner removes them. `deluser` ends the sharing of the mailboxes the user
owned.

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
| `MERON_SERVER_IMAP`, `MERON_SERVER_SMTP` | `host:port:security`, security `tls`, `starttls` or `none`. Not needed with `MERON_SERVER_SIGNIN` `local` or `oidc` and `MERON_SERVER_MAILBOX_HOSTS=any`: there may be no mail server of your own. |
| **Storage** | |
| `MERON_SERVER_MASTER_KEY` | The master key's file, created on first start. Default `$MERON_SERVER_DATA/master.key`; keep it elsewhere so a backup of the data doesn't hold its key. Must not be readable by other users. |
| `MERON_SERVER_CACHE` | Users' mail images, attachments and uploads, emptied on every start, so none of it lands in a backup of the data. A folder of the gateway's own user, mode 0700. Default: a folder in `/dev/shm` (memory) on Linux, else in the temporary folder. |
| `MERON_SERVER_MEDIA_CAP` | Bytes per user, each, of cached mail images and attachments, of decrypted mail's, and of composer uploads (kept a day); in memory, this is memory. Default 104857600 (100 MiB). |
| `MERON_SERVER_CACHE_CAP` | Bytes of all users' caches together, checked every 10 s. Past it, the oldest cached images and attachments go, of whoever holds the most first; they are fetched again when needed. Files being attached may take half of it. At least twice `MERON_SERVER_MEDIA_CAP`. Default 805306368 (768 MiB), or three times `MERON_SERVER_MEDIA_CAP` if that is more. |
| **Users and mailboxes** | |
| `MERON_SERVER_SIGNIN` | `imap` (default), `local` or `oidc`: see [Users](#users). |
| `MERON_SERVER_OIDC_ISSUER`, `MERON_SERVER_OIDC_CLIENT_ID`, `MERON_SERVER_OIDC_CLIENT_SECRET` | The provider users sign in at with `oidc`, and the gateway's client there; no secret for a public client. |
| `MERON_SERVER_PUBLIC_URL` | The gateway's address as browsers reach it, without a path. Required with `oidc`. |
| `MERON_SERVER_MAILBOX_HOSTS` | `configured` (default) or `any`: see [Mailboxes](#mailboxes). |
| `MERON_SERVER_SHARING` | `on` lets users share mailboxes with each other: see [Shared mailboxes](#shared-mailboxes). Default `off`. Turning it on makes the data folder one that earlier releases refuse. |
| `MERON_SERVER_MAX_MAILBOXES` | Mailboxes a user may have, the one they sign in with and those shared with them among them. Default 20. Lowered, it takes none away. |
| `MERON_SERVER_ALLOW_PRIVATE_HOSTS` | `1` lets a server a user names be on a private network: loopback, LAN, link-local addresses. |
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
| `MERON_SERVER_BACKGROUND` | `on` (default) lets the gateway work for users while none of their sessions is around, to push new mail to their devices; `off` offers no push, and as the gateway starts destroys every copy kept for it and every push registration: turned on again, devices register anew. Needs `MERON_SERVER_MAX_WATCHERS` above 0. |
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

### What the gateway keeps

Everything is sealed with keys derived from the master key, some also with a
secret only the user holds:

| File | What | Opened with |
| --- | --- | --- |
| `users/<id>/user.json` | The user's record: their id, the mail accounts their store holds, for `local` users a salted PBKDF2 hash of the password, and for `oidc` users the provider's subject for them and their vault's key | The master key |
| `signins/<key>` | Leads from a sign-in to a user, named by a keyed hash of the address or user name (which ignores case) | The master key |
| `sessions/`, `devices/` | Each browser's and device's session, with the password it signed in with, so a restart signs no one out | The master key and the session's token, which only the browser's cookie or the device holds |
| `users/<id>/vault.json` | The passwords and OAuth tokens of the mailboxes the user added | The master key and the password the user signs in with; for `oidc` users, the master key alone |
| `users/<id>/background.json` | A copy of the mailboxes' secrets, for push while no session is around: written as a device registers, and as the user signs in or changes mailboxes; destroyed once their last device is gone | The master key alone |
| `mailboxes/<id>/mailbox.json` | A mailbox a user shares: its servers, its password or OAuth tokens, who is in it, and a hash of each invitation | The master key alone |

Beside them, `format` holds the version of all this, in the clear. The gateway
and the administrator's commands refuse a folder of a newer version than they
know, before they open anything in it: an older gateway would drop what it
can't read. `testdata` has a folder of each version, which the tests open.

So the disk alone, master key and all, opens no session, and no vault but
those of `oidc` users; it does open the mailboxes users share. A user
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

## The API for apps

### Finding the server

Native clients (the Android, desktop and GNOME apps, in the works) start at
`GET /api/info`, which needs no sign-in:

```json
{"server": "meron", "api": 1, "name": "..", "sign_in": "imap", "mailbox_hosts": "configured", "commands": [".."]}
```

- `name`: what apps label it with (`MERON_SERVER_NAME`), left out when unset;
- `sign_in`: `imap` or `local`, so the app asks for an email address or a
  user name, or `oidc`, where `POST /api/sign-in` signs no one in (403);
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
- A push service that no longer knows a subscription has it dropped. One
  that can't take a push now (unreachable, busy, 5xx, or ntfy's 507 before
  its app has subscribed) gets it again after 5 s, 30 s and 2 min, or the
  longer `Retry-After` it gives, up to 10 min.

## Not yet

- Send later: the gateway runs no scheduler, so the composer leaves it out.
- Encrypting cached attachments: they are kept in the clear, in the cache.
