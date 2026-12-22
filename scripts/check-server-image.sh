#!/usr/bin/env bash
# Run a meron-server image the way server/deploy/compose.yaml does, against a
# throwaway mail server, and check that two users can sign in, send each other
# mail and read it, that neither sees the other's, and that neither a restart
# nor a backup put back on new volumes signs anyone out or loses anything.
#
# Usage: scripts/check-server-image.sh <image> [version it should say it is]
# Needs Docker with Compose 2.24 or later, curl and jq.
set -euo pipefail

image="${1:?image required}"
want_version="${2:-}"
repo="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
project="meron-server-check-$$"
# The image and settings of e2e/support/mailServer.ts.
mail_image="ghcr.io/docker-mailserver/docker-mailserver:16.0.1"
password="testpass"

# Compose is Docker's plugin, or a program of its own.
if docker compose version >/dev/null 2>&1; then
  compose_command=(docker compose)
else
  compose_command=(docker-compose)
fi
compose() {
  "${compose_command[@]}" -p "$project" -f "$repo/server/deploy/compose.yaml" -f "$work/override.yaml" "$@"
}
cleanup() {
  status=$?
  if [ "$status" -ne 0 ]; then
    compose logs --no-color --tail 100 meron-server >&2 || true
  fi
  compose down -v --timeout 10 >/dev/null 2>&1 || true
  rm -rf "$work"
  exit "$status"
}
trap cleanup EXIT
fail() {
  echo "check-server-image: $1" >&2
  exit 1
}

mkdir "$work/mail"
printf 'alice@mail.test|{PLAIN}%s\nbob@mail.test|{PLAIN}%s\n' "$password" "$password" >"$work/mail/postfix-accounts.cf"
printf 'auth_allow_cleartext = yes\nssl = no\n' >"$work/mail/dovecot.cf"
printf 'submission/inet/smtpd_tls_security_level=none\nsubmission/inet/smtpd_tls_auth_only=no\n' >"$work/mail/postfix-master.cf"
cat >"$work/env" <<ENV
MERON_SERVER_IMAP=mail:143:none
MERON_SERVER_SMTP=mail:587:none
ENV
{
  cat <<YAML
services:
  meron-server:
    image: $image
    pull_policy: never
    env_file: !override $work/env
    ports: !override
      - "127.0.0.1::8090"
  mail:
    image: $mail_image
    hostname: mail.mail.test
    volumes:
      - $work/mail:/tmp/docker-mailserver:Z
    environment:
      SSL_TYPE: ""
      LOG_LEVEL: warn
YAML
  for off in AMAVIS SPAMASSASSIN CLAMAV RSPAMD OPENDKIM OPENDMARC POLICYD_SPF FAIL2BAN DNSBL MTA_STS UPDATE_CHECK; do
    echo "      ENABLE_$off: \"0\""
  done
} >"$work/override.yaml"

# until_ok <what> <command...>: runs it until it succeeds, for up to 90 s.
until_ok() {
  local what="$1" deadline=$((SECONDS + 90))
  shift
  until "$@" >/dev/null 2>&1; do
    [ "$SECONDS" -lt "$deadline" ] || fail "timed out: $what"
    sleep 1
  done
}
healthy() {
  [ "$(docker inspect --format '{{.State.Health.Status}}' "$(compose ps -q meron-server)")" = healthy ]
}
started() {
  until_ok "the server is healthy" healthy
  url="http://$(compose port meron-server 8090)"
}
sign_in() {
  curl -fsS "$url/api/sign-in" -H 'Content-Type: application/json' \
    -d "$(jq -n --arg name "$1" --arg password "$2" '{name: $name, password: $password, device: "check"}')" | jq -er .token
}
# call <token> <method> <params>: the method's result.
call() {
  curl -fsS "$url/api/call" -H "Authorization: Bearer $1" -H 'Content-Type: application/json' \
    -d "$(jq -n --arg method "$2" --argjson params "$3" '{method: $method, params: $params}')" | jq -e .result
}
# has_mail <token> <subject>: syncs the user's inbox and looks for a subject.
has_mail() {
  call "$1" mail.sync '{"account_id":"mail","folder":"INBOX"}' >/dev/null &&
    call "$1" mail.threadList '{"account_id":"mail","folder_id":"INBOX"}' | grep -qF "$2"
}
# read_mail <token> <subject>: the thread of that subject, as the app reads it.
read_mail() {
  local thread
  thread="$(call "$1" mail.threadList '{"account_id":"mail","folder_id":"INBOX"}' |
    jq -er --arg subject "$2" '[.. | objects | select(.subject? == $subject and .id?)][0].id')"
  call "$1" mail.threadRead "$(jq -n --arg id "$thread" '{thread_id: $id}')"
}
send() {
  call "$1" mail.send "$(jq -n --arg to "$2" --arg subject "$3" --arg body "$4" \
    '{account_id: "mail", to: $to, subject: $subject, body: $body}')" | jq -e '.ok == true and .queued == false' >/dev/null
}

compose up -d --no-build --quiet-pull
started
if [ -n "$want_version" ]; then
  version="$(compose exec -T meron-server meron-server version)"
  [ "$version" = "$want_version" ] || fail "says it is $version, not $want_version"
fi
curl -fsS "$url/api/info" | jq -e '.server == "meron"' >/dev/null || fail "/api/info isn't the gateway's"
curl -fsS "$url/sign-in" | grep -qi '<form' || fail "no sign-in page"

until_ok "the mail server takes sign-ins" compose exec -T mail doveadm auth test alice@mail.test "$password"
until_ok "the mail server takes mail" compose exec -T mail bash -c 'exec 3<>/dev/tcp/127.0.0.1/587 && read -r -t 5 line <&3 && [[ $line == 220* ]]'
if sign_in alice@mail.test "not the password" >/dev/null 2>&1; then
  fail "signed in with a wrong password"
fi
alice="$(sign_in alice@mail.test "$password")" || fail "alice can't sign in"
bob="$(sign_in bob@mail.test "$password")" || fail "bob can't sign in"

# The web app, to a browser. Its cookie is for HTTPS: curl is handed it.
cookie="$(curl -fsS -o /dev/null -D - "$url/sign-in" -H "Origin: $url" \
  --data-urlencode email=alice@mail.test --data-urlencode "password=$password" |
  sed -n 's/^set-cookie: *\([^;]*\).*/\1/Ip' | head -1)"
page="$(curl -fsS "$url/" -H "Cookie: $cookie")" || fail "the web app doesn't load"
grep -q 'name="meron-gateway"' <<<"$page" || fail "the web app isn't the gateway's"
script="$(grep -o 'src="[^"]*\.js"' <<<"$page" | head -1 | cut -d'"' -f2)"
curl -fsS -o /dev/null "$url/${script#/}" -H "Cookie: $cookie" || fail "the web app's script doesn't load"

send "$alice" bob@mail.test "Picnic on Sunday" "Bring the blue blanket" || fail "alice can't send"
until_ok "bob gets alice's mail" has_mail "$bob" "Picnic on Sunday"
read_mail "$bob" "Picnic on Sunday" | grep -qF "Bring the blue blanket" || fail "bob can't read alice's mail"
if has_mail "$alice" "Picnic on Sunday"; then
  fail "bob's mail is in alice's inbox"
fi
send "$bob" alice@mail.test "Re: Picnic on Sunday" "The green one is warmer" || fail "bob can't send"
until_ok "alice gets bob's mail" has_mail "$alice" "Re: Picnic on Sunday"

status="$(curl -s -o /dev/null -w '%{http_code}' "$url/api/call" -H 'Content-Type: application/json' -H 'Authorization: Bearer nobody' -d '{"method":"account.list"}')"
[ "$status" = 401 ] || fail "a made-up token got $status"

if compose logs --no-color meron-server | grep -q 'runs without its sandbox'; then
  [ "${MERON_CHECK_ALLOW_NO_SANDBOX:-}" = 1 ] || fail "the workers run without their sandbox"
fi

compose restart meron-server
started
read_mail "$bob" "Picnic on Sunday" | grep -qF "Bring the blue blanket" || fail "bob's session or mail is gone after a restart"
[ "$(compose exec -T meron-server meron-server users | wc -l)" = 2 ] || fail "users doesn't list the two users"

# The backup and restore of server/README.md, onto new volumes.
backup() { compose run --rm -T --no-deps --entrypoint tar meron-server -C "$1" -cz . >"$work/$2"; }
restore() { compose run --rm -T --no-deps --entrypoint tar meron-server -C "$1" -xz <"$work/$2"; }
compose stop meron-server
backup /data data.tgz
backup /key key.tgz
compose rm -f meron-server
docker volume rm "${project}_meron-data" "${project}_meron-key" >/dev/null
restore /data data.tgz
# Without its key, the data is refused rather than taken for a new one's.
if compose run --rm -T --no-deps meron-server users >"$work/users" 2>&1; then
  fail "took data without its key"
fi
grep -q 'is missing' "$work/users" || fail "refused data without its key, but not for that: $(cat "$work/users")"
restore /key key.tgz
compose up -d --no-build meron-server
started
read_mail "$bob" "Picnic on Sunday" | grep -qF "Bring the blue blanket" || fail "bob's session or mail isn't in the backup"
echo "check-server-image: ok"
