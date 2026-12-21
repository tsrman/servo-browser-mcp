# Runtime image packed from a pre-built Linux x86_64 Release binary.
# Build context must contain `./servo-mcp` (see .github/workflows/docker-hub.yml).
FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    libegl1 libgl1 libxkbcommon0 libx11-6 \
    && rm -rf /var/lib/apt/lists/*

COPY servo-mcp /usr/local/bin/servo-mcp
RUN chmod +x /usr/local/bin/servo-mcp

ENV KOVAX_BACKEND=servo \
    KOVAX_TRANSPORT=http \
    KOVAX_PORT=3000 \
    KOVAX_BIND=0.0.0.0 \
    LIBGL_ALWAYS_SOFTWARE=1

EXPOSE 3000
ENTRYPOINT ["servo-mcp"]
