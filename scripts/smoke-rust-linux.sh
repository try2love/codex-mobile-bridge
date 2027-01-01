#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 || $(uname -s) != Linux ]]; then
  echo 'Usage: bash scripts/smoke-rust-linux.sh PATH_TO_DESKTOP' >&2
  exit 1
fi
if [[ ${CMB_TEST_DISPLAY:-} != "${DISPLAY:-}" || ! ${DISPLAY:-} =~ ^(:[1-9][0-9]*|localhost:[1-9][0-9]*|127\.0\.0\.1:[1-9][0-9]*)$ || -z ${DBUS_SESSION_BUS_ADDRESS:-} ]]; then
  echo 'Run in a dedicated Xvfb and D-Bus session. Set CMB_TEST_DISPLAY to the isolated display.' >&2
  exit 1
fi
if ! command -v ss >/dev/null 2>&1; then
  echo 'The ss command from iproute2 is required to verify Gateway listener ownership and release.' >&2
  exit 1
fi
desktop=$(realpath "$1")
umask 077
scratch=$(realpath "${TMPDIR:-/tmp}")
fixture=$(mktemp -d "$scratch/bridge-test.XXXXXXXX")
cleanup() {
  for child in "${desktop_pid:-}" "${window_manager:-}"; do
    if [[ -n $child ]] && kill -0 "$child" 2>/dev/null; then
      kill "$child" 2>/dev/null || true
      wait "$child" || true
    fi
  done
  if [[ $(realpath "$fixture") == "$scratch"/bridge-test.???????? ]]; then rm -rf -- "$fixture"; fi
}
trap cleanup EXIT
export HOME="$fixture" XDG_DATA_HOME="$fixture/data" XDG_CONFIG_HOME="$fixture/config"
export XDG_CACHE_HOME="$fixture/cache" XDG_RUNTIME_DIR="$fixture/runtime" TMPDIR="$fixture/tmp"
export GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1
unset WAYLAND_DISPLAY
mkdir "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$XDG_RUNTIME_DIR" "$TMPDIR" "$fixture/codex"
profile="$XDG_DATA_HOME/org.codexmobilebridge.rust.preview/rust-gateway"
for attempt in {1..20}; do
  gateway_port=$((20000 + RANDOM))
  listeners=$(ss -H -ltn "sport = :$gateway_port")
  if [[ -z $listeners ]]; then break; fi
done
[[ -z $listeners ]] || { echo 'Could not select a free test port.' >&2; exit 1; }
gateway_log="$profile/gateway.log"
mkdir -p "$profile"
: > "$profile/.rust-gateway-v1"
printf '{"port":%s,"lan":false,"lanInterfaces":null,"codexHome":"%s","autoStart":true,"language":"en","username":"admin","sessionHours":12,"salt":"00000000000000000000000000000000","hash":"0000000000000000000000000000000000000000000000000000000000000000"}\n' "$gateway_port" "$fixture/codex" > "$profile/profile.json"
chmod 600 "$profile/profile.json"
assert_gateway_absent() {
  local listeners
  listeners=$(ss -H -ltn "sport = :$gateway_port")
  if [[ -n $listeners ]]; then
    echo "The desktop started an unexpected HTTP listener on port $gateway_port" >&2
    return 1
  fi
  if [[ -n ${desktop_pid:-} ]]; then
    listeners=$(ss -H -ltnp)
    if [[ $listeners == *"pid=$desktop_pid,"* ]]; then
      echo 'The desktop opened a TCP listener.' >&2
      return 1
    fi
  fi
}
assert_gateway_running() {
  local listeners health
  listeners=$(ss -H -ltnp "sport = :$gateway_port")
  [[ $listeners == *"pid=$desktop_pid,"* ]] || return 1
  health=$(curl --noproxy '*' --fail --silent --show-error --max-time 2 "http://127.0.0.1:$gateway_port/api/health") || return 1
  [[ $health == *'"service":"codex-mobile-bridge"'* ]]
}
start_desktop() {
  "$desktop" &
  desktop_pid=$!
  window=''
  for attempt in {1..150}; do
    kill -0 "$desktop_pid"
    window=$(wmctrl -lp 2>/dev/null | awk -v pid="$desktop_pid" '$3 == pid {print $1; exit}' || true)
    if [[ -n $window ]] && assert_gateway_running; then
      break
    fi
    sleep 0.2
  done
  [[ -n $window ]]
  assert_gateway_running
}
close_desktop() {
  wmctrl -ic "$window"
  for attempt in {1..100}; do
    if ! kill -0 "$desktop_pid" 2>/dev/null; then break; fi
    sleep 0.1
  done
  if kill -0 "$desktop_pid" 2>/dev/null; then echo 'Window close timed out' >&2; return 1; fi
  wait "$desktop_pid"
  desktop_pid=''
  window=''
  assert_gateway_absent
}

openbox --sm-disable &
window_manager=$!
for attempt in {1..50}; do
  if wmctrl -m >/dev/null 2>&1; then break; fi
  sleep 0.2
done
wmctrl -m
start_desktop
close_desktop
echo 'Saved auto-start opened the same-process Gateway; closing the desktop released its listener'
start_desktop
close_desktop
echo 'Restarted desktop restored its Gateway and exited cleanly with no remaining listener'
