# syntax=docker/dockerfile:1
#
# Rock R Server, Rust build: the obiba/rock image (R, its packages, entrypoint and first-run
# configuration) with the Rust binary in place of the Java server.
# Build from the repository root: docker build -f packaging/docker/Dockerfile .
#

ARG ROCK_IMAGE=obiba/rock:latest

FROM rust:1-bookworm AS build
WORKDIR /src
COPY rust/app rust/app
COPY rust/rock-core rust/rock-core
COPY rust/rserve rust/rserve
RUN cargo build --release --locked --manifest-path rust/app/Cargo.toml

FROM ${ROCK_IMAGE}
COPY --from=build /src/rust/app/target/release/rock /usr/share/rock/bin/rock
COPY packaging/docker/start.sh /opt/obiba/bin/start.sh
RUN chmod +x /usr/share/rock/bin/rock /opt/obiba/bin/start.sh && \
  rm -rf /opt/java /usr/share/rock/lib
ENV JAVA_OPTS= JAVA_HOME=
