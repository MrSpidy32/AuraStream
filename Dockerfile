FROM rust:1-slim-bookworm AS builder
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends build-essential pkg-config && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/target/release/aurastream /usr/local/bin/aurastream
ENV BIND_ADDRESS=0.0.0.0 \
    PORT=8080 \
    DATA_DIR=/data \
    MIMALLOC_PURGE_DELAY=10
VOLUME ["/data"]
EXPOSE 8080
CMD ["aurastream"]
