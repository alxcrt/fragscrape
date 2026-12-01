# syntax=docker/dockerfile:1

FROM node:22-trixie-slim AS build
WORKDIR /app
# The model runs on the CPU: the GPU libraries of the runtime (285 MB) are not fetched
ENV ONNXRUNTIME_NODE_INSTALL=skip
RUN apt-get update \
 && apt-get install -y --no-install-recommends python3 make g++ \
 && rm -rf /var/lib/apt/lists/*
COPY package.json package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY tsconfig.json ./
COPY src ./src
RUN npm run build && npm prune --omit=dev
# The runtime's package carries its library for every system (250 MB): keep this one's
RUN set -eu; bin=node_modules/onnxruntime-node/bin/napi-v6; \
    case "$(uname -m)" in x86_64) arch=x64 ;; aarch64) arch=arm64 ;; *) echo "unknown machine $(uname -m)" >&2; exit 1 ;; esac; \
    test -f "$bin/linux/$arch/onnxruntime_binding.node"; \
    find "$bin" -mindepth 2 -maxdepth 2 -type d ! -path "$bin/linux/$arch" -exec rm -r {} +; \
    find "$bin" -mindepth 1 -maxdepth 1 -type d -empty -delete; \
    node -e "require('onnxruntime-node')"

FROM node:22-bookworm-slim AS model
# BRIA RMBG-2.0 (CC BY-NC 4.0) for background removal, pinned by checksum.
# Full precision on purpose: an INT8 build was ~2x faster but notched clear-glass edges.
ADD --chmod=644 --checksum=sha256:5b486f08200f513f460da46dd701db5fbb47d79b4be4b708a19444bcd4e79958 \
  https://github.com/danielgatis/rembg/releases/download/v0.0.0/bria-rmbg-2.0.onnx /models/bria-rmbg-2.0.onnx

# Debian 13 on purpose: its curl (8.x with OpenSSL 3.5) is what the second data source
# accepts; the older curl of Debian 12 and Node's own HTTP client get a bot-check page.
FROM node:22-trixie-slim
WORKDIR /app
# curl fetches the sources' pages (see above); dumb-init passes signals on and reaps the image worker
RUN apt-get update \
 && apt-get install -y --no-install-recommends dumb-init ca-certificates curl \
 && rm -rf /var/lib/apt/lists/*
ENV NODE_ENV=production \
    PORT=3000 \
    DATABASE_PATH=/app/data/fragscrape.db \
    TRUST_PROXY=1 \
    REQUIRE_API_KEY=true \
    LOG_CONSOLE_LEVEL=info \
    BG_MODEL_DIR=/app/models
COPY --from=model /models /app/models
COPY --from=build /app/node_modules ./node_modules
COPY --from=build /app/dist ./dist
COPY package.json ./
RUN mkdir -p /app/data /app/logs && chown -R node:node /app/data /app/logs
USER node
VOLUME ["/app/data"]
EXPOSE 3000
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
  CMD curl -fsS http://127.0.0.1:3000/health || exit 1
ENTRYPOINT ["dumb-init", "--"]
CMD ["node", "dist/index.js"]
