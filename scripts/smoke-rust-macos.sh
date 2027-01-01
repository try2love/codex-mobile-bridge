#!/usr/bin/env bash
set -euo pipefail

if [[ $(uname -s) != Darwin || $# != 1 ]]; then
  echo 'Usage: bash scripts/smoke-rust-macos.sh PATH_TO_APP' >&2
  exit 1
fi
umask 077
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
app=$(realpath "$1")
[[ -d $app && $app == *.app && -f $app/Contents/Info.plist ]] || exit 1
scratch=$(realpath "${TMPDIR:-/private/tmp}")
fixture=$(mktemp -d "$scratch/cmb-macos.XXXXXXXX")
cleanup() {
  if [[ -d $fixture && ! -L $fixture && $(realpath "$fixture") == "$scratch"/cmb-macos.???????? ]]; then
    rm -rf -- "$fixture"
  fi
}
trap cleanup EXIT
mkdir "$fixture/home" "$fixture/tmp"
xcrun swiftc -warnings-as-errors -module-cache-path "$fixture/modules" \
  "$root/scripts/smoke-rust-macos.swift" -o "$fixture/smoke"
HOME="$fixture/home" CFFIXED_USER_HOME="$fixture/home" TMPDIR="$fixture/tmp" \
  "$fixture/smoke" "$app" "$fixture"
