# syntax=docker/dockerfile:1.7
#
# Multi-stage build producing a static binary in a minimal image.
# The build stage runs natively on the build machine ($BUILDPLATFORM, e.g.
# arm64 on Apple Silicon) and cross-compiles with cargo-zigbuild to musl,
# so no slow QEMU emulation is involved:
#
#   docker buildx build --platform linux/amd64 -t oxwire:latest --load .

ARG RUST_VERSION=1.97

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

RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    cargo zigbuild --release --locked --target "$(cat /rust-target)" \
 && cp "target/$(cat /rust-target)/release/oxwire" /oxwire \
 && mkdir -p /data-empty

# ---------------------------------------------------------------------------

FROM gcr.io/distroless/static-debian13:nonroot
LABEL org.opencontainers.image.title="oxwire" \
      org.opencontainers.image.description="Self-hosted RSS aggregator with an MCP interface for AI digests"

COPY --from=builder /oxwire /oxwire
COPY --from=builder --chown=65532:65532 /data-empty /data

ENV OXWIRE_BIND=0.0.0.0:8080 \
    OXWIRE_DATA_DIR=/data \
    RUST_LOG=info

USER 65532:65532
VOLUME ["/data"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 CMD ["/oxwire", "healthcheck"]
ENTRYPOINT ["/oxwire"]
CMD ["serve"]
