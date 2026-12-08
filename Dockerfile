# Build tools are not application configuration. No credentials enter these stages.
FROM docker.io/library/node:22.23.1-alpine AS frontend
WORKDIR /build/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci
COPY frontend/ ./
RUN npm run build

FROM docker.io/library/rust:1.99.1-alpine AS rust-tools
RUN apk add --no-cache build-base binutils cmake pkgconf sqlite-dev

FROM rust-tools AS backend
WORKDIR /build
COPY backend/Cargo.toml backend/Cargo.lock ./backend/
COPY backend/build.rs ./backend/
COPY backend/src/ ./backend/src/
COPY crates/pullboard-core/Cargo.toml ./crates/pullboard-core/
COPY crates/pullboard-core/src/ ./crates/pullboard-core/src/
COPY api/ ./api/
WORKDIR /build/backend
ARG PULLBOARD_BUILD_VERSION
RUN PULLBOARD_BUILD_VERSION="$PULLBOARD_BUILD_VERSION" cargo build --release --locked
# Keep runtime dependencies honest: bundled SQLite and Rust TLS need no OpenSSL.
RUN ldd target/release/pullboard || test "$?" -eq 1

FROM rust-tools AS deployment
WORKDIR /build
COPY crates/pullboard-core/Cargo.toml ./crates/pullboard-core/
COPY crates/pullboard-core/src/ ./crates/pullboard-core/src/
COPY setup/Cargo.toml setup/Cargo.lock ./setup/
COPY setup/src/ ./setup/src/
COPY deploy/ ./deploy/
COPY scripts/prepare-ca-bundle.sh ./scripts/prepare-ca-bundle.sh
RUN target="$(rustc -vV | sed -n 's/^host: //p')" \
    && test -n "$target" \
    && RUSTFLAGS="-C target-feature=+crt-static" cargo build --manifest-path setup/Cargo.toml \
        --release --locked --target "$target" --bin pullboard-update \
    && cp "setup/target/$target/release/pullboard-update" /build/pullboard-update \
    && readelf -l /build/pullboard-update > /build/updater-program-headers \
    && ! grep -q INTERP /build/updater-program-headers \
    && readelf -d /build/pullboard-update > /build/updater-dynamic-headers \
    && ! grep -q NEEDED /build/updater-dynamic-headers

FROM docker.io/library/alpine:3.23 AS runtime
RUN apk add --no-cache ca-certificates \
    && addgroup -g 10001 pullboard \
    && adduser -D -H -u 10001 -G pullboard pullboard \
    && mkdir -p /app /data \
    && chown 10001:10001 /data
LABEL org.opencontainers.image.title="PullBoard" \
      org.opencontainers.image.description="Local forge attention board with explicit Jira actions" \
      org.opencontainers.image.licenses="GPL-3.0-or-later"
WORKDIR /app
COPY --from=backend /build/backend/target/release/pullboard /usr/local/bin/pullboard
COPY --from=frontend /build/frontend/dist/frontend/browser/ /app/frontend/
COPY config/container.yaml /app/config.yaml
COPY LICENSE /usr/share/licenses/pullboard/LICENSE
COPY --from=deployment /build/pullboard-update /usr/share/pullboard/deployment/pullboard-update
COPY deploy/deployment.json deploy/systemd/pullboard.container scripts/prepare-ca-bundle.sh /usr/share/pullboard/deployment/
USER 10001:10001
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/pullboard"]
CMD ["--config", "/app/config.yaml"]
