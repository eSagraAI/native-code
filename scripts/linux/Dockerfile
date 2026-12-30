# Builds the Linux packages on Ubuntu 20.04 (glibc 2.31), so they start on any
# distribution since. From the repository root:
#
#   docker build -t native-code-linux scripts/linux
#   docker run --rm -v "$PWD:/src:ro" -v native-code-linux:/work -v "$PWD/dist/linux:/out" native-code-linux
FROM ubuntu:20.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
  build-essential ca-certificates clang cmake curl dbus desktop-file-utils dpkg-dev file git libclang-dev \
  libasound2-dev libdbus-1-dev libegl1-mesa-dev libfontconfig1-dev libfreetype6-dev libvulkan-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libxcb-randr0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libxkbcommon-x11-dev \
  ninja-build openssh-client perl pkg-config python3 rsync squashfs-tools xz-utils zsh
RUN set -eu; \
  case "$(dpkg --print-architecture)" in \
    amd64) \
      node=x64; node_sha=22982235e1b71fa8850f82edd09cdae7e3f32df1764a9ec298c72d25ef2c164f; \
      tool_sha=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0; \
      runtime_sha=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d ;; \
    arm64) \
      node=arm64; node_sha=8cfd5a8b9afae5a2e0bd86b0148ca31d2589c0ea669c2d0b11c132e35d90ed68; \
      tool_sha=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158; \
      runtime_sha=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444 ;; \
  esac; \
  arch="$(uname -m)"; github=https://github.com/AppImage; \
  curl -fsSLo /tmp/node.tar.xz "https://nodejs.org/dist/v22.12.0/node-v22.12.0-linux-$node.tar.xz"; \
  curl -fsSLo /usr/local/bin/appimagetool "$github/appimagetool/releases/download/1.9.1/appimagetool-$arch.AppImage"; \
  curl -fsSLo /usr/local/lib/appimage-runtime "$github/type2-runtime/releases/download/20251108/runtime-$arch"; \
  printf '%s  %s\n' "$node_sha" /tmp/node.tar.xz "$tool_sha" /usr/local/bin/appimagetool \
    "$runtime_sha" /usr/local/lib/appimage-runtime | sha256sum -c; \
  tar -xJf /tmp/node.tar.xz -C /usr/local --strip-components=1; rm /tmp/node.tar.xz; \
  chmod +x /usr/local/bin/appimagetool
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.100.1 -c rustfmt,clippy
ENV PATH=/root/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
  APPIMAGE_RUNTIME=/usr/local/lib/appimage-runtime CARGO_TARGET_DIR=/work/target CARGO_HOME=/work/cargo
CMD ["bash", "-c", "rsync -a --delete --exclude /.git --exclude target --exclude /dist /src/ /work/src/ && cd /work/src && bash scripts/package-linux.sh --out /out"]
