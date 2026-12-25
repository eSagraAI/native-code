# Native Code Bot desktop: Xfce + TigerVNC/noVNC (Cua's MIT base image) with the
# same pinned Cua Driver release that Computer Use runs on the host.
#
# Reproducible by construction: the base is pinned by index digest and the driver
# by release asset SHA-256. Settings -> Bot desktops builds this exact context;
# the equivalent by hand is documented in docs/BOT_DESKTOPS.md.
FROM trycua/xfce-cua@sha256:274eb636f5cf3fc58f705916ee72b7a701270b3877369d08533a385c5325be9b

ARG DRIVER_VERSION
ARG DRIVER_SHA256_AMD64
ARG DRIVER_SHA256_ARM64

USER root
RUN set -eux; \
    case "$(uname -m)" in \
      x86_64) arch=x86_64; sha="$DRIVER_SHA256_AMD64" ;; \
      aarch64|arm64) arch=arm64; sha="$DRIVER_SHA256_ARM64" ;; \
      *) echo "unsupported architecture: $(uname -m)" >&2; exit 1 ;; \
    esac; \
    file="cua-driver-rs-${DRIVER_VERSION}-linux-${arch}-cli.tar.gz"; \
    curl -fsSL --retry 3 -o /tmp/driver.tar.gz \
      "https://github.com/trycua/cua/releases/download/cua-driver-rs-v${DRIVER_VERSION}/${file}"; \
    echo "${sha}  /tmp/driver.tar.gz" | sha256sum -c -; \
    install -d -m 0755 /opt/native-code; \
    tar -xzf /tmp/driver.tar.gz -C /opt/native-code --no-same-owner; \
    rm -f /tmp/driver.tar.gz; \
    chmod 0755 /opt/native-code/cua-driver; \
    /opt/native-code/cua-driver --version | grep -F "$DRIVER_VERSION"

COPY nc-driver.sh nc-handoff.sh nc-health.sh /opt/native-code/
RUN chmod 0755 /opt/native-code/*.sh; \
    install -d -m 0755 -o cua -g cua /workspace /home/cua/bots

HEALTHCHECK --interval=10s --timeout=5s --start-period=40s --retries=6 \
  CMD ["/opt/native-code/nc-health.sh"]
