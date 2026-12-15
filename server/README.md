# meron-server

**Experimental, not ready for real users, nor for many at once.** The web app
only starts, reads mail and marks it read or starred through it so far: the
frontend commands move into the core's shared command layer
(`meron-core/src/commands`) group by group, and the gateway allows each as it
lands (`allowedMethods` in `http.go`). Sync, sending, attachments, the mail
content origin and sessions that survive a restart are still to come.

A gateway that serves Meron's web app to many users. Each user signs in with
the address and password of their mailbox on one IMAP server; the gateway
checks them against that server and keeps the password in memory only, for the
session. Their requests run in a short-lived `meron-core` worker of their own
(`MERON_WORKER=1`), started on demand and closed once idle, on a headers-only
store under `$MERON_SERVER_DATA/users/<id>`, encrypted with a key derived from
`$MERON_SERVER_DATA/master.key`.

```sh
cd ../meron-core && cargo build --release && cd ../server
MERON_SERVER_DATA=/tmp/meron-server \
MERON_SERVER_CORE=$PWD/../meron-core/target/release/meron-core \
MERON_SERVER_IMAP=127.0.0.1:3143:none \
MERON_SERVER_SMTP=127.0.0.1:3587:none \
MERON_SERVER_INSECURE_COOKIES=1 \
go run .
```

| Variable | |
| --- | --- |
| `MERON_SERVER_DATA` | Master key and user profiles. Required. |
| `MERON_SERVER_CORE` | The `meron-core` binary. Required. |
| `MERON_SERVER_IMAP`, `MERON_SERVER_SMTP` | `host:port:security`, security `tls`, `starttls` or `none`. Required. |
| `MERON_SERVER_LISTEN` | Default `127.0.0.1:8090`. |
| `MERON_SERVER_STATIC` | The built frontend, served to signed-in users. |
| `MERON_SERVER_MAX_WORKERS` | Workers running at once. Default 64. |
| `MERON_SERVER_WORKER_IDLE` | How long a worker waits for its user's next request. Default `5s`. |
| `MERON_SERVER_TRUSTED_PROXIES` | Reverse proxies (addresses or CIDRs, comma-separated) whose `X-Forwarded-For` names the client, for sign-in rate limits. |
| `MERON_SERVER_INSECURE_COOKIES` | `1` drops the cookie's Secure flag, for plain-HTTP development. |

`go test .` runs the worker tests against `../meron-core/target/release/meron-core`
when it is built, and skips them otherwise.
