FROM rust:1-bookworm AS builder

WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates

RUN cargo build --release -p swarm-server

FROM debian:bookworm-slim

RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates curl \
  && rm -rf /var/lib/apt/lists/* \
  && useradd --create-home --uid 10001 swarm \
  && mkdir -p /data/uploads \
  && chown -R swarm:swarm /data

COPY --from=builder /app/target/release/swarm-server /usr/local/bin/swarm-server

USER swarm
WORKDIR /app

ENV RUST_LOG=info \
    BIND_ADDR=0.0.0.0:8080 \
    UPLOAD_DIR=/data/uploads \
    WEB_DIR=/nonexistent

VOLUME ["/data/uploads"]
EXPOSE 8080

HEALTHCHECK --interval=10s --timeout=3s --retries=5 \
  CMD curl -fsS http://localhost:8080/healthz || exit 1

CMD ["swarm-server"]
