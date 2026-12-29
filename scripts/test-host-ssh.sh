#!/usr/bin/env bash
# Adds Linux machines over SSH in containers, the way the desktop does: one
# with a working systemd, one whose systemd takes no user services, and one
# without systemd. Needs Docker and a Linux package:
#
#   scripts/package-host.sh --out dist/host
#   scripts/test-host-ssh.sh TEST_BINARY [PACKAGE_DIR]
#
# TEST_BINARY is the `ssh` test that `cargo test --no-run` built on Linux.
set -euo pipefail
binary="${1:?test binary}"
packages="${2:-dist/host}"

accounts='ssh-keygen -A && useradd -m -s /bin/bash dev && useradd -m -s /bin/bash desktop \
  && su desktop -c "mkdir -p -m 700 ~/.ssh && ssh-keygen -q -t ed25519 -N \"\" -f ~/.ssh/id_ed25519" \
  && install -d -o dev -g dev -m 700 /home/dev/.ssh \
  && install -o dev -g dev -m 600 /home/desktop/.ssh/id_ed25519.pub /home/dev/.ssh/authorized_keys'
docker build -q -t native-code-host-test:systemd - >/dev/null <<IMAGE &
FROM debian:12
RUN apt-get update -q && apt-get install -y -q --no-install-recommends systemd-sysv dbus libpam-systemd openssh-server openssh-client procps git polkitd && rm -rf /var/lib/apt/lists
RUN mkdir -p /run/sshd && $accounts
IMAGE
docker build -q -t native-code-host-test:plain - >/dev/null <<IMAGE
FROM almalinux:8
RUN dnf install -y -q openssh-server openssh-clients procps-ng git tar gzip && dnf clean all
RUN $accounts
IMAGE
wait

check() {
  case="$1"
  case "$case" in
    systemd) set -- --privileged --tmpfs /run --tmpfs /tmp:exec native-code-host-test:systemd /sbin/init ;;
    user-services-off) set -- --tmpfs /run/systemd/system native-code-host-test:plain /usr/sbin/sshd -D ;;
    no-systemd) set -- --init native-code-host-test:plain /usr/sbin/sshd -D ;;
  esac
  container="$(docker run -d --rm "$@")"
  trap 'docker rm -f "$container" >/dev/null' EXIT
  docker cp -q "$binary" "$container:/opt/ssh-test"
  docker cp -q "$packages/." "$container:/opt/packages"
  docker exec "$container" bash -c '
    chmod -R a+rX /opt
    for _ in $(seq 100); do (: < /dev/tcp/127.0.0.1/22) 2>/dev/null && break; sleep 0.2; done
    rm -f /run/nologin'
  docker exec -u desktop -e NATIVE_CODE_TEST_SSH_TARGET=dev@localhost \
    -e NATIVE_CODE_HOST_PACKAGE_DIR=/opt/packages "$container" /opt/ssh-test
  docker exec -i -u desktop "$container" ssh -T dev@localhost bash -es -- "$case" <<'CHECK'
host="$HOME/.native-code-host/bin/native-code-host"
status="$("$host" service status)"
echo "$status"
if [ "$1" = systemd ]; then
  grep -q '"installed": true' <<< "$status"
  test -e "/var/lib/systemd/linger/$USER"
fi
[ "$(ls "$HOME/.native-code-host/runtime" | wc -l)" = 1 ]
"$host" service uninstall
if "$host" connection-info; then exit 1; fi
for left in "/var/lib/systemd/linger/$USER" "$HOME/.config/systemd/user/native-code-host.service"; do
  if [ -e "$left" ]; then echo "$left is still there"; exit 1; fi
done
CHECK
}

logs="$(mktemp -d)"
trap 'rm -rf "$logs"' EXIT
cases=(systemd user-services-off no-systemd)
running=()
for case in "${cases[@]}"; do
  (check "$case") > "$logs/$case" 2>&1 &
  running+=("$!")
done
failed=0
for index in "${!cases[@]}"; do
  result=passed
  wait "${running[$index]}" || { result=FAILED; failed=1; }
  echo "== ${cases[$index]}: $result"
  if [ "$result" = FAILED ] || [ -n "${VERBOSE:-}" ]; then cat "$logs/${cases[$index]}"; fi
done
exit "$failed"
