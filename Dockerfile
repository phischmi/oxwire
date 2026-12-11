# syntax=docker/dockerfile:1.7
#
# Multi-stage build. The build stage runs natively on the build machine
# ($BUILDPLATFORM, e.g. arm64 on Apple Silicon) and cross-compiles to musl
# with cargo-zigbuild, so no QEMU emulation is involved:
#
#   docker buildx build --platform linux/amd64 -t <name>:latest --load .
#
# Shared with the sibling repository (see CLAUDE.md): everything outside the
# "project-specific" blocks must be identical in both, the sync job checks it.

ARG RUST_VERSION=1.100
# >>> project-specific
# <<< project-specific

FROM --platform=$BUILDPLATFORM rust:${RUST_VERSION}-slim-trixie AS builder
ARG TARGETARCH
ARG CARGO_ZIGBUILD_VERSION=0.24.1

RUN apt-get update \
 && apt-get install -y --no-install-recommends python3-pip ca-certificates \
 && pip3 install --break-system-packages --no-cache-dir "cargo-zigbuild==${CARGO_ZIGBUILD_VERSION}" \
 && rm -rf /var/lib/apt/lists/*

RUN case "$TARGETARCH" in \
      amd64) echo x86_64-unknown-linux-musl  > /rust-target ;; \
      arm64) echo aarch64-unknown-linux-musl > /rust-target ;; \
      *) echo "unsupported TARGETARCH $TARGETARCH" >&2; exit 1 ;; \
    esac \
 && rustup target add "$(cat /rust-target)"

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY migrations ./migrations
COPY templates ./templates
COPY static ./static
COPY src ./src
# >>> project-specific
COPY locales ./locales
# <<< project-specific

# The binary name comes from Cargo.toml, so the product name lives in one place.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    name="$(sed -n 's/^name = "\(.*\)"/\1/p' Cargo.toml | head -n1)" \
 && cargo zigbuild --release --locked --target "$(cat /rust-target)" \
 && cp "target/$(cat /rust-target)/release/$name" /app

# >>> project-specific
# Minimal root filesystem for the scratch image: CA certificates, a nonroot
# user entry, a writable /tmp and the data directory.
RUN mkdir -p /rootfs/etc/ssl/certs /rootfs/tmp /rootfs/data \
 && cp /etc/ssl/certs/ca-certificates.crt /rootfs/etc/ssl/certs/ \
 && echo 'nonroot:x:65532:65532:nonroot:/data:/sbin/nologin' > /rootfs/etc/passwd \
 && echo 'nonroot:x:65532:' > /rootfs/etc/group \
 && chmod 1777 /rootfs/tmp \
 && chown 65532:65532 /rootfs/data

# ---------------------------------------------------------------------------

# The binary is fully static and embeds its time zone database, so the
# runtime image needs nothing but CA certificates.
FROM scratch
LABEL org.opencontainers.image.title="oxwire" \
      org.opencontainers.image.description="Self-hosted RSS aggregator with an MCP interface for AI digests" \
      org.opencontainers.image.licenses="AGPL-3.0-or-later"

COPY --from=builder /rootfs/ /
COPY --from=builder /app /oxwire

ENV OXWIRE_BIND=0.0.0.0:8080 \
    OXWIRE_DATA_DIR=/data \
    SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt \
    RUST_LOG=info

USER 65532:65532
VOLUME ["/data"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 CMD ["/oxwire", "healthcheck"]
ENTRYPOINT ["/oxwire"]
CMD ["serve"]
# <<< project-specific
