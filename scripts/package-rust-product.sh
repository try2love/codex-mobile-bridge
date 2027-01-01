#!/usr/bin/env bash
# Sourced only for native desktop packaging from the build copy's root.
product_version=$(sed -n 's/^[[:space:]]*"version":[[:space:]]*"\([0-9][0-9A-Za-z.+-]*\)".*/\1/p' package.json | head -n 1)
product_identifier=$(sed -n 's/^[[:space:]]*"appId":[[:space:]]*"\([^"]*\)".*/\1/p' package.json | head -n 1)
if [[ ! $product_version =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ || ! $product_identifier =~ ^[A-Za-z0-9_-]+(\.[A-Za-z0-9_-]+)+$ ]]; then
  echo 'Cannot read a valid product version or app identifier from package.json.' >&2
  exit 1
fi
product_config="{\"version\":\"$product_version\",\"identifier\":\"$product_identifier\"}"

verify_desktop_identity() {
  local actual
  actual=$(env -u DISPLAY -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS "$1" --version)
  if [[ $actual != "$product_identifier $product_version" ]]; then
    echo 'The compiled desktop product identity does not match package.json.' >&2
    exit 1
  fi
}
