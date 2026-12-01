# Stage 1: Build Svelte 5 + Vite static bundle
FROM node:22-slim AS web-builder
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

# Stage 2: Build single Rust binary embedding web/dist
FROM rust:1.86-slim-bookworm AS rust-builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src/ ./src/
COPY tests/ ./tests/
COPY --from=web-builder /src/web/dist ./web/dist
RUN cargo build --release --locked

# Stage 3: Minimal runtime image (no Node.js, no Rust toolchain)
FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 1000 --create-home sextant \
    && mkdir -p /data \
    && chown sextant:sextant /data

COPY --from=rust-builder /src/target/release/sextant /usr/local/bin/sextant

USER sextant
WORKDIR /data
ENV SEXTANT_DB=/data/sextant.db \
    SEXTANT_HOST=0.0.0.0 \
    SEXTANT_PORT=8080

EXPOSE 8080
VOLUME ["/data"]

ENTRYPOINT ["sextant"]
CMD ["serve"]
