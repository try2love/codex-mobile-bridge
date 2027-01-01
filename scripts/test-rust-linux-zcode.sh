#!/usr/bin/env bash
# Keep the developer's desktop bus and keyring out of ZCode verification.
set -euo pipefail
umask 077
[[ $(uname -s) == Linux ]]
if (( $# > 1 )); then
  echo 'Usage: bash scripts/test-rust-linux-zcode.sh [zcode-login-native]' >&2
  exit 2
fi
workspace=$(mktemp -d /tmp/cmb-zcode.XXXXXXXX)
cleanup() {
  # WebKit can activate the document portal. Its FUSE mount may outlive dbus-run-session.
  for attempt in {1..50}; do
    [[ -d $workspace && ! -L $workspace && $(realpath "$workspace") == /tmp/cmb-zcode.???????? ]] || return 1
    if grep -Fq " $workspace/" /proc/self/mountinfo; then
      sleep 0.1
    elif (( $? == 1 )); then
      rm -rf --one-file-system -- "$workspace"
      return
    else
      return 1
    fi
  done
  echo 'An isolated ZCode fixture mount is still active. Kept its temporary directory.' >&2
  return 1
}
trap cleanup EXIT
mkdir -m 700 "$workspace"/{config,cache,data,runtime,tmp}
unset DBUS_SESSION_BUS_ADDRESS GNOME_KEYRING_CONTROL GNOME_KEYRING_PID
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export XDG_CONFIG_HOME="$workspace/config" XDG_CACHE_HOME="$workspace/cache"
export XDG_DATA_HOME="$workspace/data" XDG_RUNTIME_DIR="$workspace/runtime" TMPDIR="$workspace/tmp"
export CMB_NATIVE_FIXTURE_HOME="$workspace"
env HOME="$workspace" dbus-run-session -- bash -euo pipefail -c '
  openssl rand -hex 24 | gnome-keyring-daemon --unlock --components=secrets >/dev/null
  gnome-keyring-daemon --start --components=secrets >/dev/null
  if (( $# == 1 )); then
    timeout --kill-after=3 75 "$1"
  else
    run_tests() {
      cargo test --locked "$@" | tee "$TMPDIR/tests.log"
      grep -Eq "^test result: ok[.] [1-9][0-9]* passed" "$TMPDIR/tests.log"
    }
    run_tests -p bridge-storage --lib -- --ignored credential_vault zcode_login_unix
    run_tests -p bridge-desktop --bin bridge-desktop -- --ignored --exact desktop::tests::zcode_official_forget_clears_only_the_rust_login
  fi
' bash "$@"
