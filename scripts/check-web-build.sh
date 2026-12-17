#!/usr/bin/env bash
# Start a built web version on a throwaway profile and check that it lets
# people sign in, that its core opens the mail store, and that it serves the
# production Content-Security-Policy.
#
# Usage: scripts/check-web-build.sh <dir with meron-web and meron-core>
set -euo pipefail

bin="$(cd "${1:?directory required}" && pwd)"
profile="$(mktemp -d)"
pid=""
cleanup() {
  [ -z "$pid" ] || kill "$pid" 2>/dev/null || true
  [ -z "$pid" ] || wait "$pid" 2>/dev/null || true
  rm -rf "$profile"
}
trap cleanup EXIT

export HOME="$profile" XDG_CONFIG_HOME="$profile/config" XDG_CACHE_HOME="$profile/cache"
export WAILS_SERVER_PORT="${WAILS_SERVER_PORT:-18080}"
url="http://localhost:$WAILS_SERVER_PORT"
log="$profile/log"
# Away from the repository, where it would also find a debug core.
cd "$profile"

fail() {
  echo "check-web-build: $1" >&2
  cat "$log" >&2
  exit 1
}

password="check-web-build"
echo "$password" | "$bin/meron-web" --set-password
"$bin/meron-web" >"$log" 2>&1 &
pid=$!

for _ in $(seq 1 30); do
  curl -fs -o /dev/null "$url/sign-in" && break
  sleep 1
done
curl -fs -o /dev/null -c "$profile/cookies" --data-urlencode "password=$password" "$url/sign-in" ||
  fail "can't sign in"
headers="$(curl -fs -o /dev/null -D - -b "$profile/cookies" "$url/")" || fail "the app doesn't load"
policy="$(grep -i '^content-security-policy:' <<<"$headers")" || fail "no Content-Security-Policy"
case "$policy" in
  *unsafe-eval*) fail "serves the development Content-Security-Policy" ;;
esac

grep -q "core path=$bin/meron-core" "$log" || fail "didn't start the core next to it"
for _ in $(seq 1 30); do
  grep -q 'store key resolved' "$log" && break
  sleep 1
done
grep -q 'store key resolved.*encrypted' "$log" || fail "the core didn't open an encrypted store"
echo "check-web-build: ok"
