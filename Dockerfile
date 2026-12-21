# Stage 1: Build (Linux + Servo)
FROM rust:1.85-bookworm AS builder
WORKDIR /app

RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config libssl-dev cmake g++ git gperf \
    libdbus-1-dev libegl1-mesa-dev libfreetype6-dev libgl1-mesa-dri \
    libgles2-mesa-dev libglib2.0-dev libharfbuzz-dev liblzma-dev \
    libudev-dev libunwind-dev libvulkan1 libx11-dev libxcb-render0-dev \
    libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-x11-0 libxkbcommon0 \
    libxmu-dev libxmu6 m4 xorg-dev clang \
    gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
    libgstreamer-plugins-base1.0-dev libgstreamer-plugins-good1.0-dev \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo "fn main() {}" > src/main.rs && cargo build --release && rm -rf src
COPY src/ src/
COPY config/ config/
COPY examples/ examples/
RUN touch src/main.rs && cargo build --release

# Stage 2: Runtime
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    libegl1 libgl1 libxkbcommon0 libx11-6 \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/target/release/servo-mcp /usr/local/bin/servo-mcp

ENV KOVAX_BACKEND=servo
ENV KOVAX_TRANSPORT=http
ENV KOVAX_PORT=3000
ENV KOVAX_BIND=0.0.0.0
ENV LIBGL_ALWAYS_SOFTWARE=1

EXPOSE 3000
ENTRYPOINT ["servo-mcp"]
