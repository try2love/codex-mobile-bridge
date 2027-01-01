#!/usr/bin/env bash
set -euo pipefail

if [[ $(uname -s) != Darwin || $# -gt 1 || ( $# == 1 && $1 != --unpacked ) ]]; then
  echo 'Package the Rust desktop candidate on macOS.' >&2
  exit 1
fi
machine=$(uname -m)
case $machine in
  arm64) arch=arm64; target=aarch64-apple-darwin ;;
  x86_64) arch=x64; target=x86_64-apple-darwin ;;
  *) echo 'Unsupported macOS architecture.' >&2; exit 1 ;;
esac
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd "$root"
if [[ -n ${CARGO_BUILD_TARGET:-} && $CARGO_BUILD_TARGET != "$target" ]]; then
  echo "CARGO_BUILD_TARGET must be $target for native macOS packaging." >&2
  exit 1
fi
output="$root/dist/rust-macos"
if [[ -L $root/dist || -L $output ]]; then
  echo 'Refusing a linked macOS output directory.' >&2
  exit 1
fi
mkdir -p "$output"
source "$root/scripts/package-rust-product.sh"
target_dir=${CARGO_TARGET_DIR:-"$root/target"}
TAURI_CONFIG="$product_config" \
  cargo build --locked --release --target "$target" --target-dir "$target_dir" -p bridge-desktop -p bridge-remote -p bridge-codex
binary="$target_dir/$target/release/bridge-desktop"
helper="$target_dir/$target/release/bridge-remote"
hosted="$target_dir/$target/release/bridge-codex-hosted"
for candidate in "$binary" "$helper" "$hosted"; do
  [[ -f $candidate && -x $candidate && ! -L $candidate ]] || { echo "Missing Rust executable: $candidate" >&2; exit 1; }
  [[ $(lipo -archs "$candidate") == "$machine" ]] || { echo "Expected a native $machine Mach-O binary." >&2; exit 1; }
done
verify_desktop_identity "$binary"
cargo run --locked --release -p bridge-tools --bin build-vnt
[[ $(lipo -archs dist/vnt/bridge-vnt) == "$machine" ]] || { echo 'Expected a native VNT helper.' >&2; exit 1; }
stage=$(mktemp -d "$output/.package.XXXXXXXX")
cleanup() {
  status=$?
  if [[ -n ${stage:-} && -d $stage && $(realpath "$stage") == "$output"/.package.???????? ]]; then rm -rf -- "$stage"; fi
  return "$status"
}
trap cleanup EXIT
app="$stage/Codex Mobile Bridge.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 "$binary" "$app/Contents/MacOS/Codex Mobile Bridge"
install -m 644 LICENSE NOTICE README.md "$app/Contents/Resources/"
bash scripts/package-rust-helper.sh "$helper" "$app/Contents/Resources/remote/bridge-remote-macos-$arch"
bash scripts/package-rust-helper.sh "$hosted" "$app/Contents/Resources/codex/bridge-codex-hosted-macos-$arch" hosted
cloud_dir="$app/Contents/Resources/vnt"
mkdir -p "$cloud_dir"
install -m 755 dist/vnt/bridge-vnt "$cloud_dir/"
install -m 644 dist/vnt/{VNT-Apache-2.0.txt,Bridge-VNT-LICENSE.txt,bridge-vnt-source.tar.gz} "$cloud_dir/"
shasum -a 256 "$cloud_dir/bridge-vnt" | cut -d' ' -f1 > "$cloud_dir/bridge-vnt.sha256"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleDisplayName</key><string>Codex Mobile Bridge</string>
  <key>CFBundleExecutable</key><string>Codex Mobile Bridge</string>
  <key>CFBundleIdentifier</key><string>$product_identifier</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Codex Mobile Bridge</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$product_version</string>
  <key>CFBundleVersion</key><string>$product_version</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
if [[ $# == 1 ]]; then
  destination=$(mktemp -d "$output/unpacked-XXXXXXXX")
  mv "$app" "$destination/"
  printf 'macOS desktop directory: %s/Codex Mobile Bridge.app\n' "$destination"
  exit 0
fi
archive="bridge-desktop-macos-$arch.zip"
for destination in "$output/$archive" "$output/$archive.sha256"; do
  [[ ! -L $destination && ( ! -e $destination || -f $destination ) ]] || { echo 'Invalid archive destination.' >&2; exit 1; }
done
(
  cd "$stage"
  ditto -c -k --sequesterRsrc --keepParent "$app" "$archive"
  shasum -a 256 "$archive" > "$archive.sha256"
  mv -f "$archive" "$archive.sha256" "$output/"
)
printf 'macOS Rust candidate: %s/%s\nSHA-256: %s\n' "$output" "$archive" "$(cut -d ' ' -f 1 "$output/$archive.sha256")"
