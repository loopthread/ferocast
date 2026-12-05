# ---- Stage 1: build the web UI ----
FROM node:26-alpine AS web
WORKDIR /app/web
COPY web/package.json web/pnpm-lock.yaml ./
# Node 26 no longer bundles Corepack, so install the pinned pnpm directly.
RUN npm install -g pnpm@9.15.9 && pnpm install --frozen-lockfile
COPY web/ ./
RUN pnpm build

# ---- Stage 2: build the Rust binary ----
FROM rust:1.99.1-bookworm AS builder
RUN apt-get update && apt-get install -y --no-install-recommends libssl-dev pkg-config && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
# Warm a cached dependency layer from the manifests alone so later source
# changes recompile only ferocast. rust-embed reads web/dist only when the
# real crate is compiled, so placeholder sources suffice here.
RUN mkdir src \
    && printf 'fn main() {}' > src/main.rs \
    && cargo build --release \
    && rm -rf src target/release/ferocast target/release/deps/ferocast*
COPY --from=web /app/web/dist ./web/dist
COPY src ./src
RUN cargo build --release

# ---- Stage 3: runtime image ----
FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 ferocast \
    && useradd --system --uid 10001 --gid ferocast --no-create-home --home-dir /data --shell /usr/sbin/nologin ferocast \
    && mkdir -p /data \
    && chown ferocast:ferocast /data
COPY --from=builder /app/target/release/ferocast /usr/local/bin/ferocast
USER ferocast
EXPOSE 8090
VOLUME ["/data"]
# Any HTTP status line means the server is up; /health may answer with a
# redirect when HTTPS redirection is enabled.
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
    CMD bash -c 'exec 3<>/dev/tcp/127.0.0.1/8090 && printf "GET /health HTTP/1.0\r\n\r\n" >&3 && read -r status <&3 && [[ $status == HTTP/* ]]'
ENTRYPOINT ["/usr/local/bin/ferocast"]
CMD ["--host", "0.0.0.0", "--port", "8090", "--data-dir", "/data"]
