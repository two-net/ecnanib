# syntax=docker/dockerfile:1

ARG RUST_VERSION=1.96

FROM rust:${RUST_VERSION}-slim-trixie AS build
WORKDIR /build
# All that the build reads: `templates/` and `static/` are compiled into the
# binary.
COPY Cargo.toml Cargo.lock ./
COPY src src
COPY static static
COPY templates templates
RUN cargo build --release --locked

FROM debian:trixie-slim
# Outbound calls trust the certificate authorities of the system. The image
# sets none of the variables that the service does not start with (CFG-002).
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 ecnanib \
    && useradd --system --uid 10001 --gid 10001 --no-create-home \
        --home-dir /var/lib/ecnanib --shell /usr/sbin/nologin ecnanib \
    && install --directory --owner 10001 --group 10001 --mode 700 /var/lib/ecnanib
COPY --from=build /build/target/release/ecnanib /usr/local/bin/ecnanib
USER 10001:10001
# A relative `logging.file.directory` is under this directory.
WORKDIR /var/lib/ecnanib
# Mount the configuration file at the path below, with mode 600 and owned by
# user 10001. The service listens on a loopback address only (SEC-001): give
# the container the network of its host, or that of the proxy.
ENTRYPOINT ["ecnanib"]
CMD ["/etc/ecnanib/config.toml"]
