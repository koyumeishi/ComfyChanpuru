# syntax=docker/dockerfile:1
# ComfyChanpuru — source-built image (multi-stage).
#
#   docker build -f Dockerfile -t comfy-chanpuru-web:dev .
#   docker run --rm -p 127.0.0.1:8765:8765 \
#     -e COMFYC_API_TOKEN=change-me \
#     -e COMFYUI_INTERNAL_URL=http://host.docker.internal:8188 \
#     -e COMFYUI_PUBLIC_URL=http://localhost:8188 \
#     --add-host host.docker.internal:host-gateway \
#     -v comfy-data:/data/comfyc comfy-chanpuru-web:dev
#
# The server binds 0.0.0.0 inside the container, so an API token is
# required (fail-closed by design; see docs/en/human/deployment.md).
# All state lives under COMFYC_USER_DIR (/data/comfyc) — mount a volume there.

FROM rust:1-slim-bookworm AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY examples ./examples
COPY recipes ./recipes
COPY docs/fixtures ./docs/fixtures
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --locked --release -p comfyc-cli -p comfyc-lsp -p comfyc-web \
    && mkdir -p /out \
    && cp target/release/comfyc /out/comfyc \
    && cp target/release/comfyc-lsp /out/comfyc-lsp \
    && cp target/release/comfyc-web /out/comfyc-web

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 appuser \
    && mkdir -p /data/comfyc \
    && chown -R appuser:appuser /data
COPY --from=builder /out/ /usr/local/bin/
COPY recipes /app/recipes
COPY examples /app/examples
COPY docs/fixtures /app/docs/fixtures
WORKDIR /app
USER appuser
ENV COMFYC_USER_DIR=/data/comfyc
VOLUME ["/data/comfyc"]
EXPOSE 8765
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8765/healthz || exit 1
ENTRYPOINT ["comfyc-web", "--host", "0.0.0.0", "--port", "8765"]
