# Build context is the repository root so the relay can path-depend on
# crates/native-code-cloud-protocol:
#
#   docker build -f services/relay/Dockerfile -t nativecode-relay:dev .
#
# syntax=docker/dockerfile:1

FROM rust:1.100-bookworm AS build
WORKDIR /src
COPY crates/native-code-cloud-protocol crates/native-code-cloud-protocol
# The protocol crate belongs to the desktop workspace; a minimal stub root
# satisfies that path without copying the whole desktop workspace.
COPY services/relay/docker-workspace.toml crates/native-code-gpui/Cargo.toml
COPY services/relay services/relay
RUN cd services/relay \
    && cargo build --locked --release --bin nativecode-relay \
    && strip target/release/nativecode-relay

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --user-group --no-create-home --shell /usr/sbin/nologin relay
COPY --from=build /src/services/relay/target/release/nativecode-relay /usr/local/bin/nativecode-relay
USER 10001
ENV BIND_ADDR=0.0.0.0:8080
EXPOSE 8080
CMD ["nativecode-relay"]
