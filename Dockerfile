# CoSTOS daemon (costosd) as a small container image.
#
# The HAT (no arguments), shadow mode next to vbus2influx (--shadow URL,
# ARCHITECTURE 9), or the simulator (--sim). The image also holds the bring-up tool /costos-bringup
# (docs/bring-up.md).
#
# Build (one architecture, the host's):
#   docker build -t costos .
# Multi-arch, as CI does:
#   docker buildx build --platform linux/amd64,linux/arm64 -t costos .
#
# Run in shadow mode on the Pi that runs vbus2influx:
#   docker run -d --name costos --network host \
#     -v costos:/data -e TZ=Europe/Berlin \
#     ghcr.io/isarrider/costos --shadow http://localhost:11110/
# (vbus2influx elsewhere: its address instead of localhost.)
#
# With the HAT the container needs the GPIO chips, the PWM and the 1-Wire
# buses: /dev/gpiochip*, and /sys (PWM export, /sys/bus/w1). Simplest
# (the Pi 5 from scratch and a tighter way without --privileged:
# docs/bring-up.md sections 6 and 7):
# --restart unless-stopped is required: it starts CoSTOS after a reboot
# or power cut, and again after the stall guard ends a hung daemon
# (docs/bring-up.md 6.4).
#   docker run -d --name costos --restart unless-stopped --network host --privileged \
#     -v costos:/data -e TZ=Europe/Berlin \
#     ghcr.io/isarrider/costos --hat --shadow http://localhost:11110/
# (after a boot the metrics wait until the host's kernel reports the
# clock synchronized; the container shares that kernel, no mount needed).
# (no arguments after the image name once CoSTOS drives the pump.) The bring-up tool, with
# costosd stopped (a line can only be held once):
#   docker run --rm --privileged --entrypoint /costos-bringup \
#     ghcr.io/isarrider/costos s1 --ohms 1100
#
# /data must be mounted: a named volume created once (docker volume create
# costos, then -v costos:/data, as above), or a host directory
# (-v /some/dir:/data). It holds the settings
# revisions and the counters. The image declares no VOLUME on purpose, so
# Docker never creates an anonymous volume that silently takes the state
# and is lost on the next `docker rm`.
#
# How it is built: the compiler runs natively on the build machine
# (BUILDPLATFORM) and cross-compiles a static musl binary for the target
# with cargo-zigbuild, as in vbus2influx. No emulation, so an arm64 image
# builds in about the same time as an amd64 one. The binaries need nothing
# from the image (no libc; no CA certificates: vbus2influx is plain HTTP
# and the alarm mails' TLS uses the Mozilla roots compiled in; the time
# zone database is built in; GPIO goes through ioctls on
# /dev/gpiochip*), so the final image is `scratch`.

FROM --platform=$BUILDPLATFORM rust:1-bookworm AS build
ARG TARGETARCH
RUN pip3 install --break-system-packages --no-cache-dir ziglang cargo-zigbuild \
 || (apt-get update && apt-get install -y --no-install-recommends python3-pip \
     && pip3 install --break-system-packages --no-cache-dir ziglang cargo-zigbuild)
WORKDIR /src
# The pinned Rust (rust-toolchain.toml) and the musl targets, in a layer
# of their own: rebuilt only when the toolchain file changes.
COPY rust-toolchain.toml ./
RUN rustup toolchain install \
 && rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl \
 && rustc --version
COPY . .
# The commit this image is built from, shown on Settings → Diagnostics
# (CI passes github.sha; empty in a local build: "local build").
ARG COSTOS_COMMIT=""
RUN case "$TARGETARCH" in \
      amd64) T=x86_64-unknown-linux-musl ;; \
      arm64) T=aarch64-unknown-linux-musl ;; \
      *) echo "unsupported architecture $TARGETARCH" >&2; exit 1 ;; \
    esac \
 && cargo zigbuild --release --locked -p costosd -p costos-bringup --target "$T" \
 && cp "target/$T/release/costosd" /costosd \
 && cp "target/$T/release/costos-bringup" /costos-bringup

FROM scratch
COPY --from=build /costosd /costosd
COPY --from=build /costos-bringup /costos-bringup
# Local time for the anti-seize window and the night check.
ENV TZ=Europe/Berlin
# The state directory is fixed to the mount point. Without arguments
# after the image name it runs the HAT; everything else of an
# installation is set on the web interface. Bring-up and development
# only: `--hat --shadow URL` beside the BX, `--shadow URL` with no HAT,
# `--sim --days 2` for a simulated run.
# Is the control loop running? `costos-bringup health` asks costosd's
# /healthz on 127.0.0.1:8080 (the image has no shell or curl). 503 when no
# control second came for 10 s, no answer when costosd or its web interface
# isn't up. The start period covers the HAT's self-test (about 20 s) before
# the web interface starts. Docker only marks the container unhealthy
# (docker ps, monitors); restarting is --restart's job when the process
# exits. It asks at the web address in the settings, and at 8080 too
# (where costosd listens when it can't open that address).
HEALTHCHECK --interval=30s --timeout=5s --start-period=60s --retries=3 \
  CMD ["/costos-bringup", "health"]
ENTRYPOINT ["/costosd", "--state-dir", "/data"]
