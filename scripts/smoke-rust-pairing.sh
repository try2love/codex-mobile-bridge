#!/usr/bin/env bash
set -euo pipefail

# Both browser engines and the CLI must see the same private test interface.
cd -- "$(dirname -- "$0")/.."
unset HTTP_PROXY HTTPS_PROXY ALL_PROXY http_proxy https_proxy all_proxy
exec unshare -Urn bash -ec '
  ip link set lo up
  ip link add cmbtest0 type dummy
  ip addr add 192.168.231.10/24 dev cmbtest0
  ip link set cmbtest0 up
  exec node scripts/smoke-rust-web.cjs --pairing "$@"
' pairing "$@"
