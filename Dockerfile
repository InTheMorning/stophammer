# check=skip=SecretsUsedInArgOrEnv
#
# KEY_PATH is the path of the signing key, not a secret. The BuildKit check
# SecretsUsedInArgOrEnv matches the name "KEY" and gives a false warning. A
# check directive must be the first line of the file.
# Runtime image for stophammer indexer/community roles.
# Build all main-workspace binaries, then copy the runtime subset into a minimal image.

FROM rust:alpine AS chef

RUN apk add --no-cache \
    build-base \
    cmake \
    linux-headers \
    musl-dev \
    perl \
    pkgconf \
 && cargo install cargo-chef

WORKDIR /build

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
COPY --from=planner /build/recipe.json recipe.json
RUN cargo chef cook --release --bins --recipe-path recipe.json

COPY . .
# build.rs puts these two values into /node/info. The release workflow passes
# them. They come after `cargo chef cook`, so they do not spoil its cache.
ARG STOPHAMMER_GIT_REVISION
ARG STOPHAMMER_BUILT_AT
ENV STOPHAMMER_GIT_REVISION=$STOPHAMMER_GIT_REVISION \
    STOPHAMMER_BUILT_AT=$STOPHAMMER_BUILT_AT
RUN cargo build --release --bin stophammer --bin gen_openapi

# ── Runtime ────────────────────────────────────────────────────────────────────

FROM alpine:3.24@sha256:294b683cb724975bec92580e1e685676bd4b50bda910ddb8c51d4cabeaec77e6 AS stophammer-runtime

RUN apk add --no-cache ca-certificates sqlite \
 && addgroup -S stophammer \
 && adduser -S -G stophammer stophammer \
 && mkdir -p /data \
 && chown stophammer:stophammer /data

WORKDIR /data
COPY --from=builder /build/target/release/stophammer /usr/local/bin/stophammer
COPY --from=builder /build/target/release/gen_openapi /usr/local/bin/gen_openapi

USER stophammer

# mimalloc returns free memory immediately. Without this value, a write load used
# about 50 MiB more memory (docs/reviews/index-request-measurements.md).
ENV MIMALLOC_PURGE_DELAY=0
ENV DB_PATH=/data/stophammer.db
ENV KEY_PATH=/data/signing.key
ENV BIND=0.0.0.0:8008

EXPOSE 8008

FROM stophammer-runtime AS stophammer-indexer
CMD ["stophammer"]

FROM stophammer-runtime AS stophammer-node

ENV NODE_MODE=community

CMD ["stophammer"]
