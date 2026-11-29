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
# Settings revisions and counters live here: mount a host directory.
VOLUME /data
# Local time for the anti-seize window and the night check.
ENV TZ=Europe/Berlin
ENTRYPOINT ["/costosd"]
# Default: shadow mode against vbus2influx on the same host (needs
# --network host). Pass other arguments to override, e.g.
#   docker run --rm costos --state-dir /data --sim --days 2
CMD ["--state-dir", "/data", "--vbus", "http://localhost:11110/"]
