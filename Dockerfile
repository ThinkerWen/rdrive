# syntax=docker/dockerfile:1.7

ARG NODE_VERSION=22
ARG RUST_VERSION=1.89
ARG PNPM_VERSION=12.30.1

FROM node:${NODE_VERSION}-bookworm-slim AS web-build
ARG PNPM_VERSION
WORKDIR /build/web

RUN npm install --global pnpm@${PNPM_VERSION}

COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN pnpm install --frozen-lockfile

COPY web/ ./
RUN pnpm build

FROM rust:${RUST_VERSION}-bookworm AS server-build
WORKDIR /src

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY migrations ./migrations
COPY src ./src

RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    cargo build --release --locked \
      --bin rdrive \
      --bin rdrive-worker \
      --bin rdrive-migrate \
      --bin rdrive-admin \
    && mkdir -p /out \
    && cp target/release/rdrive \
          target/release/rdrive-worker \
          target/release/rdrive-migrate \
          target/release/rdrive-admin \
          /out/

FROM debian:bookworm-slim AS runtime
ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
      ca-certificates \
      curl \
      ffmpeg \
      libheif-examples \
      tzdata \
      webp \
      tini \
    && rm -rf /var/lib/apt/lists/*

RUN groupadd --gid 10001 rdrive \
    && useradd \
      --uid 10001 \
      --gid rdrive \
      --home-dir /data \
      --shell /usr/sbin/nologin \
      rdrive

WORKDIR /app

COPY --from=server-build /out/rdrive /usr/local/bin/rdrive
COPY --from=server-build /out/rdrive-worker /usr/local/bin/rdrive-worker
COPY --from=server-build /out/rdrive-migrate /usr/local/bin/rdrive-migrate
COPY --from=server-build /out/rdrive-admin /usr/local/bin/rdrive-admin
COPY --from=web-build /build/web/dist /app/web/dist

RUN mkdir -p /data && chown -R rdrive:rdrive /data /app

ENV RDRIVE_BIND=0.0.0.0:2778 \
    RDRIVE_DATA_DIR=/data \
    RDRIVE_WEB_DIR=/app/web/dist

EXPOSE 2778
VOLUME ["/data"]

USER rdrive

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD curl -fsS http://127.0.0.1:2778/api/v1/health > /dev/null || exit 1

ENTRYPOINT ["tini", "-g", "--"]
CMD ["rdrive"]
