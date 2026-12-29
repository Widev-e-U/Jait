# Build from packages/gateway-rust/src. Only the adapter files enter the build context.
FROM h4ckf0r0day/obscura:0.3.0@sha256:8c6e2fb1af6cf9f87285b84ee2f4d1205e922dc27b5eb81d454136046a326cdd AS upstream
FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends \
    bash ca-certificates fonts-dejavu-core fonts-liberation libgcc-s1 libstdc++6 \
    python3 python3-pil python3-websockets socat \
    && rm -rf /var/lib/apt/lists/*
COPY --from=upstream /obscura /usr/local/bin/obscura
COPY --from=upstream /obscura-worker /usr/local/bin/obscura-worker
RUN obscura --version && python3 -B -c "import PIL.Image, websockets"

FROM runtime AS browser
WORKDIR /opt/jait
COPY security/obscura/bridge.py security/obscura/viewer.py runtime/preview_mount/obscura_click_guard.js ./
RUN python3 -B -c "import bridge, viewer"
USER 65534:65534
# The gateway always supplies its own fixed entrypoint. A bare image must not
# open a server or accept any connections.
CMD ["/usr/local/bin/obscura", "--version"]
