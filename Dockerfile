FROM rust:1.85-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libcurl4-openssl-dev libsqlite3-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /build
COPY rust/Cargo.toml ./
COPY rust/src ./src
RUN cargo build --release

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libcurl4 libsqlite3-0 iputils-ping && rm -rf /var/lib/apt/lists/*
COPY --from=build /build/target/release/smotritel /usr/local/bin/smotritel
WORKDIR /app
ENTRYPOINT ["/usr/local/bin/smotritel"]
