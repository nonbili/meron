# check=skip=SecretsUsedInArgOrEnv
# (MERON_SERVER_MASTER_KEY is the path of the key, not the key.)
#
# meron-server, meron-core and the web app in one image. Build from the repository's root:
#
#   docker build -f server/deploy/Dockerfile -t meron-server .
#
# and run it with compose.yaml beside this file, which says how.

FROM docker.io/library/rust:1-trixie AS core
# libdbus for the keyring crate, perl for the vendored OpenSSL of SQLCipher,
# protoc and the messages it comes with for Signal's.
RUN apt-get update \
 && apt-get install -y --no-install-recommends libdbus-1-dev pkg-config perl \
      protobuf-compiler libprotobuf-dev \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY meron-core/ meron-core/
RUN cargo build --release --locked --manifest-path meron-core/Cargo.toml --bin meron-core

FROM docker.io/library/golang:1.26-trixie AS gateway
# The Go of server/go.mod's toolchain line, where this image's is older: by
# itself it would build with its own.
ENV GOTOOLCHAIN=auto
WORKDIR /src/server
COPY server/go.mod server/go.sum* ./
RUN go mod download
COPY server/ ./
# The release, from server-release.yml: `meron-server version` says it.
ARG VERSION=
RUN CGO_ENABLED=0 go build -trimpath -ldflags "-s -w -X main.version=$VERSION" -o /meron-server .

FROM docker.io/oven/bun:1 AS web
WORKDIR /src
# The frontend, and what its build reads from beside it: the translations
# (scripts/i18n), the app's constants and version.
COPY locales/ locales/
COPY scripts/i18n/ scripts/i18n/
COPY meron-core/src/app/constants.json meron-core/src/app/
COPY desktop/wails.json desktop/
COPY desktop/frontend/ desktop/frontend/
# The translations' script writes the mobile apps' strings too, into folders
# it doesn't make: here they are thrown away.
RUN mkdir -p mobile/android/src/main/java/jp/nonbili/meron mobile/ios/Meron mobile/ios/MeronWidgets \
 && cd desktop/frontend && bun install --frozen-lockfile && bun run build

FROM docker.io/library/debian:trixie-slim
# tzdata-legacy: the old names of zones, which a device may still use.
RUN apt-get update \
 && apt-get install -y --no-install-recommends libdbus-1-3 ca-certificates tzdata tzdata-legacy \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 10001 meron \
 && useradd --system --uid 10001 --gid meron --no-create-home --shell /usr/sbin/nologin meron \
 && install -d -m 0700 -o meron -g meron /data /key
COPY --from=core /src/meron-core/target/release/meron-core /usr/local/bin/
COPY --from=gateway /meron-server /usr/local/bin/
COPY --from=web /src/desktop/frontend/dist /usr/local/share/meron-server/web
# /data: users' stores, records and sessions. /key: the master key, created
# on first start, in a volume of its own so a backup of the one doesn't hold
# the other. The cache goes in memory: mount a tmpfs at /run/meron.
ENV MERON_SERVER_CORE=/usr/local/bin/meron-core \
    MERON_SERVER_DATA=/data \
    MERON_SERVER_MASTER_KEY=/key/master.key \
    MERON_SERVER_CACHE=/run/meron/cache \
    MERON_SERVER_STATIC=/usr/local/share/meron-server/web \
    MERON_SERVER_LISTEN=0.0.0.0:8090
VOLUME ["/data", "/key"]
USER meron
EXPOSE 8090
# What Podman builds leaves this out, unless built with --format docker.
HEALTHCHECK --interval=30s --timeout=10s --start-period=30s --start-interval=1s \
  CMD ["/usr/local/bin/meron-server", "health"]
ENTRYPOINT ["/usr/local/bin/meron-server"]
