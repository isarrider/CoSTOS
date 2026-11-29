# CoSTOS daemon (costosd) as a small container image.
#
# For now: shadow mode next to vbus2influx (ARCHITECTURE 9), or the
# simulator. No hardware access is needed or wanted; the HAT backend comes
# later.
#
# Build (one architecture, the host's):
#   docker build -t costos .
# Multi-arch, as CI does:
#   docker buildx build --platform linux/amd64,linux/arm64 -t costos .
#
# Run in shadow mode on the Pi that runs vbus2influx:
#   docker run -d --name costos --network host \
#     -v /srv/costos:/data -e TZ=Europe/Berlin \
#     ghcr.io/isarrider/costos
# vbus2influx elsewhere or on another port:
#   ... -e COSTOS_VBUS_HOST=192.168.1.20 -e COSTOS_VBUS_PORT=11110 ...
#
# /data must be mounted (-v host-dir:/data): it holds the settings
# revisions and the counters. The image declares no VOLUME on purpose, so
# Docker never creates an anonymous volume that silently takes the state
# and is lost on the next `docker rm`.
#
# How it is built: the compiler runs natively on the build machine
# (BUILDPLATFORM) and cross-compiles a static musl binary for the target
# with cargo-zigbuild, as in vbus2influx. No emulation, so an arm64 image
# builds in about the same time as an amd64 one. The binary needs nothing
# from the image (no libc, no CA certificates: vbus2influx is plain HTTP;
# the time zone database is built in), so the final image is `scratch`.

FROM --platform=$BUILDPLATFORM rust:1-bookworm AS build
ARG TARGETARCH
RUN pip3 install --break-system-packages --no-cache-dir ziglang cargo-zigbuild \
 || (apt-get update && apt-get install -y --no-install-recommends python3-pip \
     && pip3 install --break-system-packages --no-cache-dir ziglang cargo-zigbuild)
RUN rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
WORKDIR /src
COPY . .
RUN case "$TARGETARCH" in \
      amd64) T=x86_64-unknown-linux-musl ;; \
      arm64) T=aarch64-unknown-linux-musl ;; \
      *) echo "unsupported architecture $TARGETARCH" >&2; exit 1 ;; \
    esac \
 && cargo zigbuild --release --locked -p costosd --target "$T" \
 && cp "target/$T/release/costosd" /costosd

FROM scratch
COPY --from=build /costosd /costosd
# Local time for the anti-seize window and the night check.
ENV TZ=Europe/Berlin
# Where vbus2influx is (override with -e). localhost needs --network host.
ENV COSTOS_VBUS_HOST=localhost
ENV COSTOS_VBUS_PORT=11110
ENTRYPOINT ["/costosd"]
# Default: shadow mode against vbus2influx at COSTOS_VBUS_HOST and
# COSTOS_VBUS_PORT. Pass other arguments to override, e.g.
#   docker run --rm -v /tmp/c:/data costos --state-dir /data --sim --days 2
CMD ["--state-dir", "/data", "--shadow"]
