# syntax=docker/dockerfile:1.7
# Minimal multi-arch LanLink image (~25 MB) for NAS (Synology / QNAP / Unraid / fnOS / TrueNAS),
# Linux servers, and Private VPS Relay nodes (`linux/amd64` & `linux/arm64`).
#
# Build from source:
#   docker build -t lanlink:latest .
#
# Fast build in CI using prebuilt binaries (`target=prebuilt`):
#   docker build --target prebuilt --build-arg PREBUILT_DIR=dist/lanlink-cli-linux-x86_64 -t lanlink:latest .

ARG EASYTIER_VERSION=v2.6.4
ARG PREBUILT_DIR=dist/lanlink-cli-linux-x86_64

# ---------------------------------------------------------------------------
# Stage 1: Build static musl `lanlink` CLI binary from source
# ---------------------------------------------------------------------------
FROM rust:1.88-alpine AS rust-builder
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY core/Cargo.toml core/Cargo.lock ./core/
COPY core/src ./core/src
WORKDIR /src/core
RUN cargo build --release --locked --bin lanlink-cli --no-default-features

# ---------------------------------------------------------------------------
# Stage 2: Fetch & cryptographically verify official EasyTier Linux binaries
# ---------------------------------------------------------------------------
FROM alpine:3.21 AS easytier-fetcher
ARG TARGETARCH
ARG EASYTIER_VERSION
RUN apk add --no-cache curl unzip
RUN set -eux; \
    case "${TARGETARCH:-amd64}" in \
      amd64) ET_ARCH="x86_64";  ET_SHA="61b659eaedba658fa66fe47d17e1426cdd77e5d02fa15fed447bb4357c09dfd6" ;; \
      arm64) ET_ARCH="aarch64"; ET_SHA="f533ec25a7ea714e09f645615012200278058525795cc3bb690ff011aec1a70f" ;; \
      *) echo "Unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
    esac; \
    ZIP="easytier-linux-${ET_ARCH}-${EASYTIER_VERSION}.zip"; \
    URL="https://github.com/EasyTier/EasyTier/releases/download/${EASYTIER_VERSION}/${ZIP}"; \
    curl -fsSL "$URL" -o "/tmp/${ZIP}"; \
    echo "${ET_SHA}  /tmp/${ZIP}" | sha256sum -c -; \
    mkdir -p /out /tmp/et; \
    unzip -q "/tmp/${ZIP}" -d /tmp/et; \
    find /tmp/et -type f \( -name easytier-core -o -name easytier-cli \) -exec cp {} /out/ \;; \
    chmod 755 /out/easytier-core /out/easytier-cli

# ---------------------------------------------------------------------------
# Stage 3A: Fast runtime image from CI prebuilt tarball dir (`--target prebuilt`)
# ---------------------------------------------------------------------------
FROM alpine:3.21 AS prebuilt
ARG PREBUILT_DIR
RUN apk add --no-cache ca-certificates iproute2 tzdata && \
    mkdir -p /usr/local/lib/lanlink/bin /usr/local/share/doc/lanlink /data
COPY ${PREBUILT_DIR}/lanlink /usr/local/bin/lanlink
COPY ${PREBUILT_DIR}/bin/easytier-core /usr/local/lib/lanlink/bin/easytier-core
COPY ${PREBUILT_DIR}/bin/easytier-cli /usr/local/lib/lanlink/bin/easytier-cli
COPY LICENSE THIRD_PARTY_NOTICES.md /usr/local/share/doc/lanlink/
COPY licenses/ /usr/local/share/doc/lanlink/licenses/
COPY scripts/docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh
RUN ln -sf /usr/local/bin/lanlink /usr/local/bin/lanlink-cli && \
    chmod 755 /usr/local/bin/lanlink /usr/local/lib/lanlink/bin/easytier-core \
      /usr/local/lib/lanlink/bin/easytier-cli /usr/local/bin/docker-entrypoint.sh
VOLUME ["/data"]
ENV LANLINK_DATA_DIR=/data \
    LANLINK_EASYTIER_DIR=/usr/local/lib/lanlink/bin
ENTRYPOINT ["/usr/local/bin/docker-entrypoint.sh"]

# ---------------------------------------------------------------------------
# Stage 3B (default): Runtime image built from source
# ---------------------------------------------------------------------------
FROM alpine:3.21 AS runtime
RUN apk add --no-cache ca-certificates iproute2 tzdata && \
    mkdir -p /usr/local/lib/lanlink/bin /usr/local/share/doc/lanlink /data
COPY --from=rust-builder /src/core/target/release/lanlink-cli /usr/local/bin/lanlink
COPY --from=easytier-fetcher /out/easytier-core /usr/local/lib/lanlink/bin/easytier-core
COPY --from=easytier-fetcher /out/easytier-cli /usr/local/lib/lanlink/bin/easytier-cli
COPY LICENSE THIRD_PARTY_NOTICES.md /usr/local/share/doc/lanlink/
COPY licenses/ /usr/local/share/doc/lanlink/licenses/
COPY scripts/docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh
RUN ln -sf /usr/local/bin/lanlink /usr/local/bin/lanlink-cli && \
    chmod 755 /usr/local/bin/lanlink /usr/local/lib/lanlink/bin/easytier-core \
      /usr/local/lib/lanlink/bin/easytier-cli /usr/local/bin/docker-entrypoint.sh
VOLUME ["/data"]
ENV LANLINK_DATA_DIR=/data \
    LANLINK_EASYTIER_DIR=/usr/local/lib/lanlink/bin
ENTRYPOINT ["/usr/local/bin/docker-entrypoint.sh"]
