# syntax=docker/dockerfile:1

# Debian 13 in both stages: the executable links the C library of the stage it is built
# in, and the service needs Debian 13's curl (see the last stage).
FROM rust:1.100.1-slim-trixie AS build
WORKDIR /app
# What the image libraries are built with here: a C and C++ compiler and cmake (libaom,
# libwebp, mozjpeg), nasm (their hand-written assembly: without it AVIF and JPEG are
# several times slower), perl and pkg-config (their build scripts)
RUN apt-get update \
 && apt-get install -y --no-install-recommends build-essential cmake nasm perl pkg-config ca-certificates \
 && rm -rf /var/lib/apt/lists/*
COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
COPY src ./src
COPY assets ./assets
# Cargo reads the manifest's benchmarks before it builds anything
COPY benches ./benches
# The registry and the build directory are kept between builds; the executable is copied
# out of the kept directory, which is not part of the image
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    cargo build --release --locked --bin fragscrape \
 && cp target/release/fragscrape /fragscrape

FROM debian:trixie-slim AS model
# BRIA RMBG-2.0 (CC BY-NC 4.0) for background removal, pinned by checksum.
# Full precision on purpose: an INT8 build was ~2x faster but notched clear-glass edges.
ADD --chmod=644 --checksum=sha256:5b486f08200f513f460da46dd701db5fbb47d79b4be4b708a19444bcd4e79958 \
  https://github.com/danielgatis/rembg/releases/download/v0.0.0/bria-rmbg-2.0.onnx /models/bria-rmbg-2.0.onnx

# Debian 13 on purpose: its curl (8.x with OpenSSL 3.5) is what the second data source
# accepts; the older curl of Debian 12 gets a bot-check page.
FROM debian:trixie-slim
WORKDIR /app
# curl fetches the sources' pages (see above); dumb-init passes signals on and reaps the
# image worker; the C++ runtime is what the model's library (ONNX Runtime, linked into the
# executable) needs
RUN apt-get update \
 && apt-get install -y --no-install-recommends dumb-init ca-certificates curl libstdc++6 libgcc-s1 \
 && rm -rf /var/lib/apt/lists/* \
 # The same user and group numbers as before (the Node image's "node"): the data volume
 # and compose.yaml's tmpfs belong to 1000
 && groupadd --gid 1000 app && useradd --uid 1000 --gid 1000 --no-create-home --shell /usr/sbin/nologin app
ENV NODE_ENV=production \
    PORT=3000 \
    DATABASE_PATH=/app/data/fragscrape.db \
    TRUST_PROXY=1 \
    REQUIRE_API_KEY=true \
    LOG_CONSOLE_LEVEL=info \
    BG_MODEL_DIR=/app/models
COPY --from=model /models /app/models
COPY --from=build /fragscrape /app/fragscrape
RUN mkdir -p /app/data /app/logs && chown -R app:app /app/data /app/logs
USER app
VOLUME ["/app/data"]
EXPOSE 3000
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
  CMD curl -fsS http://127.0.0.1:3000/health || exit 1
ENTRYPOINT ["dumb-init", "--"]
CMD ["/app/fragscrape"]
