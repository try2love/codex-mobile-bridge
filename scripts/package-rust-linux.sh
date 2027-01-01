#!/usr/bin/env bash
set -euo pipefail

unpacked=false
if [[ $# == 2 && $1 == desktop && $2 == --unpacked ]]; then
  unpacked=true
  set -- desktop
fi
if [[ $# != 1 || ( $1 != cli && $1 != desktop && $1 != remote && $1 != relay ) || $(uname -s) != Linux ]]; then
  echo 'Usage on Linux: bash scripts/package-rust-linux.sh cli|desktop [--unpacked]|remote|relay' >&2
  exit 1
fi
case $(uname -m) in
  x86_64) arch=x64; target=x86_64-unknown-linux-gnu; machine=X86-64 ;;
  aarch64) arch=arm64; target=aarch64-unknown-linux-gnu; machine=AArch64 ;;
  *) echo 'Unsupported Linux architecture' >&2; exit 1 ;;
esac
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd "${CMB_LINUX_BUILD_COPY:-$root}"
if [[ $PWD != "$root" ]]; then
  [[ -f .cmb-build-copy && $(cat .cmb-build-copy) == "$root" ]] || exit 1
fi
if [[ -n ${CARGO_BUILD_TARGET:-} && $CARGO_BUILD_TARGET != "$target" ]]; then
  echo "CARGO_BUILD_TARGET must be $target for native Linux packaging." >&2
  exit 1
fi
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
if [[ $CARGO_TARGET_DIR != /* ]]; then
  CARGO_TARGET_DIR=$(realpath -m "$PWD/$CARGO_TARGET_DIR")
fi
export CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR="$CARGO_TARGET_DIR" CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR"
for directory in "$PWD" "$CARGO_TARGET_DIR" "${TMPDIR:-/tmp}"; do
  mkdir -p "$directory"
  mount=$(findmnt -n -T "$(realpath "$directory")" -o FSTYPE)
  case "$mount" in
    ''|9p|drvfs|fuseblk|ntfs|ntfs3)
      echo "Expected Linux storage for build path $directory, got $mount; use bash scripts/cargo-linux.sh package-linux $1." >&2
      exit 1
      ;;
  esac
done
verify_elf() {
  local executable=$1 header
  [[ -f $executable && -x $executable && ! -L $executable ]] || { echo "Missing executable artifact: $executable" >&2; exit 1; }
  header=$(LC_ALL=C readelf -h "$executable")
  grep -q 'Class:.*ELF64' <<< "$header" || { echo 'The artifact is not ELF64.' >&2; exit 1; }
  grep -q 'Data:.*little endian' <<< "$header" || { echo 'The artifact is not little-endian ELF.' >&2; exit 1; }
  grep -Eq 'OS/ABI:.*UNIX - (System V|GNU)' <<< "$header" || { echo 'The artifact has an unsupported Linux ELF ABI.' >&2; exit 1; }
  grep -Eq 'Type:.*(EXEC|DYN)' <<< "$header" || { echo 'The artifact is not an ELF executable.' >&2; exit 1; }
  grep -q "Machine:.*$machine" <<< "$header" || { echo "The artifact machine does not match Linux $arch ($target)." >&2; exit 1; }
}
verify_libraries() {
  local libraries
  libraries=$(LC_ALL=C ldd "$1")
  if grep -q 'not found' <<< "$libraries"; then
    echo "$libraries" >&2
    exit 1
  fi
  printf '%s\n' "$libraries"
}

if [[ $1 != relay ]]; then
  cargo build --release --locked --target "$target" --target-dir "$CARGO_TARGET_DIR" -p bridge-remote
  remote_helper="$CARGO_TARGET_DIR/$target/release/bridge-remote"
  verify_elf "$remote_helper"
  verify_libraries "$remote_helper" >/dev/null
fi
if [[ $1 == remote ]]; then
  output="$root/.local/remote-helper/linux-$arch"
  for directory in "$root/.local" "$root/.local/remote-helper" "$output"; do
    if [[ -L $directory ]]; then
      echo "Refusing a linked helper export directory: $directory" >&2
      exit 1
    fi
    mkdir -p "$directory"
  done
  bash "$root/scripts/package-rust-helper.sh" "$remote_helper" "$output"
  printf 'Linux %s helper exported: %s/bridge-remote\n' "$arch" "$output"
  exit 0
fi
binary="bridge-$1"
name="$binary-linux-$arch"
build=(cargo build --release --locked --target "$target" --target-dir "$CARGO_TARGET_DIR" -p "$binary")
if [[ $1 == desktop ]]; then
  source "$root/scripts/package-rust-product.sh"
  build+=(-p bridge-codex)
  TAURI_CONFIG="$product_config" "${build[@]}"
else
  "${build[@]}"
fi
executable="$CARGO_TARGET_DIR/$target/release/$binary"
verify_elf "$executable"
libraries=$(verify_libraries "$executable")
if [[ $1 == cli || $1 == relay ]]; then
  if grep -Ei 'lib(gtk|webkit|javascriptcoregtk|gdk|ayatana|appindicator|X11|wayland)' <<< "$libraries"; then
    echo "$binary must not require graphics libraries." >&2
    exit 1
  fi
fi
if [[ $1 == cli || $1 == desktop ]]; then
  cargo run --locked --release -p bridge-tools --bin build-vnt
  verify_elf dist/vnt/bridge-vnt
  verify_libraries dist/vnt/bridge-vnt >/dev/null
fi
if [[ $1 == cli ]]; then
  env -u DISPLAY -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS PATH='' "$executable" --version
elif [[ $1 == desktop ]]; then
  verify_desktop_identity "$executable"
fi
output="$PWD/dist/rust-linux"
mkdir -p "$output"
stage=$(mktemp -d "$output/.package.XXXXXXXX")
trap '[[ $(realpath "$stage") == "$output"/.package.???????? ]] && rm -rf -- "$stage"' EXIT
mkdir "$stage/$name"
install -m 755 "$executable" "$stage/$name/$binary"
install -m 644 LICENSE NOTICE "$stage/$name/"
if [[ $1 == desktop ]]; then
  hosted="$CARGO_TARGET_DIR/$target/release/bridge-codex-hosted"
  verify_elf "$hosted"
  verify_libraries "$hosted" >/dev/null
  bash "$root/scripts/package-rust-helper.sh" "$hosted" "$stage/$name/resources/codex/bridge-codex-hosted-linux-$arch" hosted
fi
if [[ $1 == cli || $1 == desktop ]]; then
  cloud_dir="$stage/$name/resources/vnt"
  mkdir -p "$cloud_dir"
  install -m 755 dist/vnt/bridge-vnt "$cloud_dir/"
  install -m 644 dist/vnt/{VNT-Apache-2.0.txt,Bridge-VNT-LICENSE.txt,bridge-vnt-source.tar.gz} "$cloud_dir/"
  sha256sum "$cloud_dir/bridge-vnt" | cut -d' ' -f1 > "$cloud_dir/bridge-vnt.sha256"
fi
if [[ $1 == relay ]]; then
  install -m 644 "$root/docs/shared-relay.md" "$stage/$name/README.md"
  install -m 644 "$root/deploy/relay/codex-bridge-relay.service" "$stage/$name/"
else
  install -m 644 "$root/docs/linux-rust.md" "$stage/$name/README.md"
  helper_directory="$stage/$name/resources/remote/bridge-remote-linux-$arch"
  bash "$root/scripts/package-rust-helper.sh" "$remote_helper" "$helper_directory"
fi
if $unpacked; then
  destination=$(mktemp -d "$output/unpacked-XXXXXXXX")
  mv -- "$stage/$name" "$destination/"
  printf 'Linux desktop directory: %s/%s\n' "$destination" "$name"
  exit 0
fi
cd "$stage"
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 --mode=u+rwX,go+rX,go-w -cf - "$name" | gzip -n > "$name.tar.gz"
sha256sum "$name.tar.gz" > "$name.tar.gz.sha256"
mv -f -- "$name.tar.gz" "$name.tar.gz.sha256" "$output/"
printf 'Linux package %s/%s.tar.gz\n' "$output" "$name"
