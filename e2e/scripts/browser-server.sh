#!/bin/sh
# Serves Playwright's WebKit from its official container, for hosts its own
# build does not run on (Playwright builds WebKit for Ubuntu). Then run:
#   PW_TEST_CONNECT_WS_ENDPOINT=ws://127.0.0.1:3333/ bun run test
set -eu
cd "$(dirname "$0")/.."
version=$(node -p "require('@playwright/test/package.json').version")
port=${PW_BROWSER_PORT:-3333}
# Host networking, so the browser reaches the web app on 127.0.0.1.
exec docker run --rm --init --name meron-e2e-browser --network host \
  "mcr.microsoft.com/playwright:v$version-noble" \
  sh -c "cd /tmp && npx -y playwright@$version run-server --port $port --host 127.0.0.1"
