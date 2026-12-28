FROM rust:1-slim-trixie AS build
WORKDIR /build
RUN apt-get update \
    && apt-get install -y --no-install-recommends gcc libc6-dev \
    && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --locked --release

FROM debian:trixie-slim
RUN mkdir /data && chown 10001:10001 /data
COPY --from=build /build/target/release/game_relay_server /usr/local/bin/game_relay_server
USER 10001:10001
ENV DATA_DIR=/data
ENTRYPOINT ["/usr/local/bin/game_relay_server"]
