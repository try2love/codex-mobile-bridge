#!/usr/bin/env bash
set -euo pipefail

source_root=$(realpath "$1")
temporary=$(realpath "${TMPDIR:-/tmp}")
fixture=$(mktemp -d "$temporary/bridge-macos-packaging.XXXXXXXX")
cleanup() {
  if [[ $(realpath "$fixture") == "$temporary"/bridge-macos-packaging.???????? ]]; then
    rm -rf -- "$fixture"
  fi
}
trap cleanup EXIT
root="$fixture/checkout with spaces"
mkdir -p "$root/scripts" "$fixture/tools"
cp "$source_root/scripts/package-rust-macos.sh" "$source_root/scripts/package-rust-helper.sh" "$source_root/scripts/package-rust-product.sh" "$root/scripts/"
cp "$source_root/package.json" "$source_root/Cargo.toml" "$root/"
touch "$root/LICENSE" "$root/NOTICE" "$root/README.md"
cat > "$fixture/tools/uname" <<'TOOL'
#!/bin/bash
case $1 in
  -s) echo Darwin ;;
  -m) echo "$MACHINE" ;;
  *) exit 1 ;;
esac
TOOL
cat > "$fixture/tools/cargo" <<'TOOL'
#!/bin/bash
set -euo pipefail
if [[ $1 == run ]]; then
  [[ $* == 'run --locked --release -p bridge-tools --bin build-vnt' ]]
  mkdir -p dist/vnt
  printf 'VNT fixture\n' > dist/vnt/bridge-vnt
  chmod 755 dist/vnt/bridge-vnt
  printf 'VNT license\n' > dist/vnt/VNT-Apache-2.0.txt
  printf 'Bridge license\n' > dist/vnt/Bridge-VNT-LICENSE.txt
  tar -czf dist/vnt/bridge-vnt-source.tar.gz Cargo.toml
  exit 0
fi
[[ $TAURI_CONFIG == *'"identifier":"io.github.try2love.codexmobilebridge"'* ]]
[[ $* == *"--target $TARGET "* && $* == *'-p bridge-desktop -p bridge-remote'* ]]
mkdir -p "$CARGO_TARGET_DIR/$TARGET/release"
for binary in bridge-desktop bridge-remote bridge-codex-hosted; do
  printf '%s %s\n' "$binary" "$MACHINE" > "$CARGO_TARGET_DIR/$TARGET/release/$binary"
  chmod 755 "$CARGO_TARGET_DIR/$TARGET/release/$binary"
done
version=$(sed -n 's/.*"version":"\([^"]*\)".*/\1/p' <<< "$TAURI_CONFIG")
printf '#!/bin/sh\necho "io.github.try2love.codexmobilebridge %s"\n' "$version" > "$CARGO_TARGET_DIR/$TARGET/release/bridge-desktop"
TOOL
cat > "$fixture/tools/lipo" <<'TOOL'
#!/bin/bash
[[ $1 == -archs && -x $2 ]] || exit 1
echo "${MACHO_ARCH:-$MACHINE}"
TOOL
cat > "$fixture/tools/plutil" <<'TOOL'
#!/bin/bash
[[ $1 == -lint && -f $2 ]] || exit 1
grep -q '<key>CFBundleIdentifier</key><string>io.github.try2love.codexmobilebridge</string>' "$2"
TOOL
cat > "$fixture/tools/ditto" <<'TOOL'
#!/bin/bash
set -euo pipefail
[[ $1 == -c && $2 == -k && $3 == --sequesterRsrc && $4 == --keepParent ]]
helper="$5/Contents/Resources/remote/bridge-remote-macos-$ARCH/bridge-remote"
[[ -x $helper && -x "$5/Contents/MacOS/Codex Mobile Bridge" ]]
digest=$(shasum -a 256 < "$helper" | cut -d ' ' -f 1)
grep -Fq "\"sha256\": \"$digest\"" "$helper.manifest.json"
grep -Fq '"platform": "macos"' "$helper.manifest.json"
grep -Fq "\"architecture\": \"$CPU\"" "$helper.manifest.json"
hosted="$5/Contents/Resources/codex/bridge-codex-hosted-macos-$ARCH/bridge-codex-hosted"
[[ -x $hosted ]]
digest=$(shasum -a 256 < "$hosted" | cut -d' ' -f1)
grep -Fq "\"sha256\": \"$digest\"" "$hosted.manifest.json"
grep -Fq '"protocol": "cmb-codex-hosted/1"' "$hosted.manifest.json"
grep -Fq "\"architecture\": \"$CPU\"" "$hosted.manifest.json"
printf 'synthetic archive %s\n' "$MACHINE" > "$6"
TOOL
chmod 755 "$fixture/tools/"*
export PATH="$fixture/tools:$PATH" CARGO_TARGET_DIR="$fixture/target with spaces"
for machine in x86_64 arm64; do
  if [[ $machine == arm64 ]]; then
    export CPU=aarch64 ARCH=arm64
  else
    export CPU=x86_64 ARCH=x64
  fi
  export MACHINE="$machine" TARGET="$CPU-apple-darwin"
  CARGO_BUILD_TARGET="$TARGET" bash "$root/scripts/package-rust-macos.sh"
  CARGO_BUILD_TARGET="$TARGET" bash "$root/scripts/package-rust-macos.sh" --unpacked > "$fixture/unpacked.log"
  app=$(sed -n 's/^macOS desktop directory: //p' "$fixture/unpacked.log")
  [[ $app == "$root/dist/rust-macos"/unpacked-????????/'Codex Mobile Bridge.app' ]]
  [[ -x "$app/Contents/MacOS/Codex Mobile Bridge" && -f "$app/Contents/Info.plist" ]]
  [[ -x "$app/Contents/Resources/remote/bridge-remote-macos-$ARCH/bridge-remote" ]]
  [[ -x "$app/Contents/Resources/codex/bridge-codex-hosted-macos-$ARCH/bridge-codex-hosted" ]]
  [[ -x "$app/Contents/Resources/vnt/bridge-vnt" && -f "$app/Contents/Resources/vnt/bridge-vnt-source.tar.gz" ]]
  archive="bridge-desktop-macos-$ARCH.zip"
  (
    cd "$root/dist/rust-macos"
    shasum -a 256 -c "$archive.sha256"
    [[ $(cut -d ' ' -f 3- "$archive.sha256") == "$archive" ]]
  )
  if CARGO_BUILD_TARGET=invalid-apple-darwin bash "$root/scripts/package-rust-macos.sh"; then exit 1; fi
  if CARGO_BUILD_TARGET="$TARGET" MACHO_ARCH=other bash "$root/scripts/package-rust-macos.sh"; then exit 1; fi
done
printf 'macOS packaging fixtures passed\n'
