#!/bin/sh
# Launch an unpacked Rust package. Keep the CLI executable in place while serving.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
host=desktop
if [ "${1:-}" = --cli ]; then
  host=cli
  shift
elif [ "$#" -ne 0 ]; then
  printf '%s\n' 'Usage: ./start-linux.sh [--cli [--help|--version]]' >&2
  exit 2
fi
case "$(uname -m)" in
  x86_64) arch=x64 ;;
  aarch64|arm64) arch=arm64 ;;
  *) printf '%s\n' 'This build supports Linux x64 and ARM64.' >&2; exit 1 ;;
esac
package="bridge-$host-linux-$arch"
app="$root/dist/rust-linux/$package/bridge-$host"
if [ ! -f "$app" ] || [ ! -x "$app" ] || [ -L "$app" ]; then
  printf 'Verify and extract %s.tar.gz in dist/rust-linux first. See docs/linux-rust.md.\n' "$package" >&2
  exit 1
fi
umask 077
exec "$app" "$@"
