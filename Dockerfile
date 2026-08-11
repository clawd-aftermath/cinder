# syntax=docker/dockerfile:1.7
FROM rust:1.96-bookworm AS builder

WORKDIR /app
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src \
    && echo 'fn main() {}' > src/main.rs \
    && touch src/lib.rs \
    && cargo build --release --locked \
    && rm -rf src target/release/deps/cinder-* target/release/deps/libcinder-* target/release/cinder \
    && find target/release/.fingerprint -maxdepth 1 -type d -name 'aftermath-cinder-*' -exec rm -rf {} +

COPY src/ src/
RUN cargo build --release --locked --offline

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=builder /app/target/release/cinder /usr/local/bin/cinder
ENTRYPOINT ["/usr/local/bin/cinder"]
