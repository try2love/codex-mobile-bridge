#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 || $(uname -s) != Linux ]]; then
  echo 'Usage on Linux: bash tests/fixtures/linux-packaging.sh SOURCE_ROOT' >&2
  exit 1
fi
source_root=$(realpath "$1")
temporary=$(realpath "${TMPDIR:-/tmp}")
fixture=$(mktemp -d "$temporary/bridge-linux-packaging.XXXXXXXX")
cleanup() {
  local status=$?
  trap - EXIT
  if [[ $(realpath "$fixture") == "$temporary"/bridge-linux-packaging.???????? ]]; then
    rm -rf -- "$fixture"
  fi
  exit "$status"
}
trap cleanup EXIT
root="$fixture/source"
tools="$fixture/tools"
mkdir -p "$root/scripts" "$root/docs" "$root/deploy/relay" "$tools" "$fixture/tmp"
cp "$source_root/scripts/package-rust-linux.sh" "$source_root/scripts/package-rust-helper.sh" "$source_root/scripts/package-rust-product.sh" "$root/scripts/"
cp "$source_root/package.json" "$root/"
cp "$source_root/start-linux.sh" "$root/"
cp "$source_root/deploy/relay/codex-bridge-relay.service" "$root/deploy/relay/"
cp "$source_root/docs/shared-relay.md" "$root/docs/"
printf 'fixture license\n' > "$root/LICENSE"
printf 'fixture notice\n' > "$root/NOTICE"
printf 'fixture guide\n' > "$root/docs/linux-rust.md"
# A Windows checkout copied to WSL can retain CRLF in Cargo.toml.
printf '[workspace.package]\r\nversion = "0.1.0"\r\n' > "$root/Cargo.toml"
cat > "$tools/uname" <<'TOOL'
#!/bin/bash
set -euo pipefail
case $1 in
  -s) printf '%s\n' "${CMB_FIXTURE_SYSTEM:-Linux}" ;;
  -m) printf '%s\n' "${CMB_FIXTURE_ARCH:-x86_64}" ;;
  *) exit 1 ;;
esac
TOOL
cat > "$tools/findmnt" <<'TOOL'
#!/bin/bash
printf '%s\n' "${CMB_FIXTURE_STORAGE:-ext4}"
TOOL
cat > "$tools/cargo" <<'TOOL'
#!/bin/bash
set -euo pipefail
if [[ $1 == run ]]; then
  [[ $* == 'run --locked --release -p bridge-tools --bin build-vnt' ]]
  mkdir -p dist/vnt
  printf '#!/bin/sh\necho "VNT fixture"\n' > dist/vnt/bridge-vnt
  chmod 755 dist/vnt/bridge-vnt
  printf 'VNT license\n' > dist/vnt/VNT-Apache-2.0.txt
  printf 'Bridge license\n' > dist/vnt/Bridge-VNT-LICENSE.txt
  tar -czf dist/vnt/bridge-vnt-source.tar.gz Cargo.toml
  exit 0
fi
printf '%s\n' "$@" > "$CMB_FIXTURE_CARGO_LOG"
target='' target_directory='' packages=()
while (($#)); do
  case $1 in
    build|--release|--locked) shift ;;
    --target) target=$2; shift 2 ;;
    --target-dir) target_directory=$2; shift 2 ;;
    -p) packages+=("$2"); shift 2 ;;
    *) echo "Unexpected cargo argument: $1" >&2; exit 1 ;;
  esac
done
[[ $target == *-unknown-linux-gnu && $target_directory == /* && ${#packages[@]} -gt 0 ]]
[[ $CARGO_TARGET_DIR == "$target_directory" && $CARGO_BUILD_TARGET_DIR == "$target_directory" && $CARGO_BUILD_BUILD_DIR == "$target_directory" ]]
for package in "${packages[@]}"; do
[[ $package == bridge-* ]]
artifact=$package
[[ $package != bridge-codex ]] || artifact=bridge-codex-hosted
output="$target_directory/$target/release/$artifact"
mkdir -p "$(dirname "$output")"
if [[ $package == bridge-desktop ]]; then
  [[ $TAURI_CONFIG == *'"identifier":"io.github.try2love.codexmobilebridge"'* ]]
  version=$(sed -n 's/.*"version":"\([^"]*\)".*/\1/p' <<< "$TAURI_CONFIG")
  [[ -n $version ]]
else
  [[ -z ${TAURI_CONFIG:-} || " ${packages[*]} " == *' bridge-desktop '* ]]
  version='helper'
fi
cat > "$output" <<ARTIFACT
#!/bin/sh
if [ '$package' = bridge-desktop ] && [ "\${1:-}" = --version ]; then
  echo "io.github.try2love.codexmobilebridge ${CMB_FIXTURE_PRODUCT_VERSION:-$version}"
  exit 0
fi
printf '%s\n' '$package fixture $target'
ARTIFACT
chmod 755 "$output"
done
TOOL
cat > "$tools/readelf" <<'TOOL'
#!/bin/bash
set -euo pipefail
[[ $1 == -h && -f $2 ]]
printf 'ELF Header:\n  Class: %s\n  Data: %s\n  OS/ABI: %s\n  Type: %s\n  Machine: %s\n' \
  "${CMB_FIXTURE_CLASS:-ELF64}" "${CMB_FIXTURE_DATA:-little endian}" \
  "${CMB_FIXTURE_ABI:-UNIX - System V}" "${CMB_FIXTURE_TYPE:-DYN (Position-Independent Executable file)}" \
  "${CMB_FIXTURE_MACHINE:-Advanced Micro Devices X86-64}"
TOOL
cat > "$tools/ldd" <<'TOOL'
#!/bin/bash
printf 'libc.so.6 => /lib/libc.so.6 (0x00000000)\n'
if [[ ${CMB_FIXTURE_GRAPHICS:-} == 1 ]]; then
  printf 'libgtk-3.so.0 => /lib/libgtk-3.so.0 (0x00000000)\n'
fi
TOOL
chmod 755 "$tools/"*
base=(env "PATH=$tools:$PATH" "TMPDIR=$fixture/tmp" CMB_LINUX_BUILD_COPY= CARGO_TARGET_DIR=relative-target
  CARGO_BUILD_TARGET_DIR=/unexpected-target CARGO_BUILD_BUILD_DIR=/unexpected-build "CMB_FIXTURE_CARGO_LOG=$fixture/cargo.log")
packager="$root/scripts/package-rust-linux.sh"
expect_failure() {
  local expected=$1
  shift
  if "$@" > "$fixture/failure.log" 2>&1; then
    echo "Expected packaging failure: $expected" >&2
    cat "$fixture/failure.log" >&2
    exit 1
  fi
  if ! grep -Fq "$expected" "$fixture/failure.log"; then
    cat "$fixture/failure.log" >&2
    exit 1
  fi
}
for architecture in x86_64 aarch64; do
  if [[ $architecture == x86_64 ]]; then
    archive_arch=x64 target=x86_64-unknown-linux-gnu machine='Advanced Micro Devices X86-64'
  else
    archive_arch=arm64 target=aarch64-unknown-linux-gnu machine=AArch64
  fi
  for variant in relay cli desktop; do
    binary="bridge-$variant"
    mkdir -p "$root/relative-target/release"
    printf 'stale host artifact\n' > "$root/relative-target/release/$binary"
    if ! "${base[@]}" "CMB_FIXTURE_ARCH=$architecture" "CMB_FIXTURE_MACHINE=$machine" "CARGO_BUILD_TARGET=$target" \
      bash "$packager" "$variant" > "$fixture/success.log" 2>&1; then
      cat "$fixture/success.log" >&2
      exit 1
    fi
    archive="$root/dist/rust-linux/$binary-linux-$archive_arch.tar.gz"
    [[ -f $archive ]]
    (cd "$root/dist/rust-linux" && sha256sum -c "$binary-linux-$archive_arch.tar.gz.sha256")
    unpacked="$fixture/unpacked-$variant-$archive_arch"
    mkdir "$unpacked"
    tar -xzf "$archive" -C "$unpacked"
    cmp "$unpacked/$binary-linux-$archive_arch/$binary" "$root/relative-target/$target/release/$binary"
    if cmp -s "$unpacked/$binary-linux-$archive_arch/$binary" "$root/relative-target/release/$binary"; then
      echo 'Packaged a stale host artifact' >&2
      exit 1
    fi
    grep -Fxq -- "$target" "$fixture/cargo.log"
    grep -Fxq -- "$root/relative-target" "$fixture/cargo.log"
    if [[ $variant == relay ]]; then
      package="$unpacked/$binary-linux-$archive_arch"
      cmp "$package/README.md" "$root/docs/shared-relay.md"
      cmp "$package/codex-bridge-relay.service" "$root/deploy/relay/codex-bridge-relay.service"
      grep -Fq 'ExecStart=/opt/codex-mobile-bridge/bridge-relay ' "$package/codex-bridge-relay.service"
      [[ ! -e $package/resources && ! -e $root/relative-target/$target/release/bridge-remote ]]
      continue
    fi
    tar -xzf "$archive" -C "$root/dist/rust-linux"
    args=()
    if [[ $variant == cli ]]; then
      args=(--cli --version)
      vnt="$unpacked/$binary-linux-$archive_arch/resources/vnt"
      [[ -x $vnt/bridge-vnt ]]
      for file in bridge-vnt VNT-Apache-2.0.txt Bridge-VNT-LICENSE.txt bridge-vnt-source.tar.gz; do
        cmp "$vnt/$file" "$root/dist/vnt/$file"
      done
      [[ $(sha256sum "$vnt/bridge-vnt" | cut -d' ' -f1) == "$(cat "$vnt/bridge-vnt.sha256")" ]]
    fi
    launched=$("${base[@]}" "CMB_FIXTURE_ARCH=$architecture" sh "$root/start-linux.sh" "${args[@]}")
    [[ $launched == "$binary fixture $target" ]]
    expect_failure 'Usage:' sh "$root/start-linux.sh" --lan
    helper_directory="$unpacked/$binary-linux-$archive_arch/resources/remote/bridge-remote-linux-$archive_arch"
    helper="$helper_directory/bridge-remote"
    manifest="$helper_directory/bridge-remote.manifest.json"
    [[ -x $helper && -f $manifest ]]
    if [[ $variant == desktop ]]; then
      hosted="$unpacked/$binary-linux-$archive_arch/resources/codex/bridge-codex-hosted-linux-$archive_arch/bridge-codex-hosted"
      cmp "$hosted" "$root/relative-target/$target/release/bridge-codex-hosted"
      [[ $(sha256sum "$hosted" | cut -d ' ' -f 1) == "$(sed -n 's/.*"sha256": "\([^"]*\)".*/\1/p' "$hosted.manifest.json")" ]]
      grep -Fq '"protocol": "cmb-codex-hosted/1"' "$hosted.manifest.json"
      grep -Fq "\"architecture\": \"$architecture\"" "$hosted.manifest.json"
      "${base[@]}" "CMB_FIXTURE_ARCH=$architecture" "CMB_FIXTURE_MACHINE=$machine" "CARGO_BUILD_TARGET=$target" \
        bash "$packager" desktop --unpacked > "$fixture/dir.log"
      payload=$(sed -n 's/^Linux desktop directory: //p' "$fixture/dir.log")
      [[ $payload == "$root/dist/rust-linux"/unpacked-????????/bridge-desktop-linux-"$archive_arch" ]]
      diff -r "$unpacked/$binary-linux-$archive_arch" "$payload"
    fi
    cmp "$helper" "$root/relative-target/$target/release/bridge-remote"
    helper_hash=$(sha256sum "$helper" | cut -d ' ' -f 1)
    grep -Fq "\"sha256\": \"$helper_hash\"" "$manifest"
    grep -Fq "\"architecture\": \"$architecture\"" "$manifest"
    grep -Fq '"platform": "linux"' "$manifest"
  done
  "${base[@]}" "CMB_FIXTURE_ARCH=$architecture" "CMB_FIXTURE_MACHINE=$machine" "CARGO_BUILD_TARGET=$target" \
    bash "$packager" remote
  exported="$root/.local/remote-helper/linux-$archive_arch"
  cmp "$exported/bridge-remote" "$helper"
  cmp "$exported/bridge-remote.manifest.json" "$manifest"
done
expect_failure 'CARGO_BUILD_TARGET must be x86_64-unknown-linux-gnu' \
  "${base[@]}" CMB_FIXTURE_ARCH=x86_64 CARGO_BUILD_TARGET=aarch64-unknown-linux-gnu bash "$packager" cli
expect_failure 'Expected Linux storage' \
  "${base[@]}" CARGO_BUILD_TARGET= CMB_FIXTURE_STORAGE=9p bash "$packager" cli
expect_failure 'The artifact machine does not match Linux x64' \
  "${base[@]}" CARGO_BUILD_TARGET= CMB_FIXTURE_MACHINE=AArch64 bash "$packager" cli
expect_failure 'The artifact is not ELF64' \
  "${base[@]}" CARGO_BUILD_TARGET= CMB_FIXTURE_CLASS=ELF32 bash "$packager" desktop
expect_failure 'The artifact is not little-endian ELF' \
  "${base[@]}" CARGO_BUILD_TARGET= CMB_FIXTURE_DATA='big endian' bash "$packager" cli
expect_failure 'unsupported Linux ELF ABI' \
  "${base[@]}" CARGO_BUILD_TARGET= CMB_FIXTURE_ABI='UNIX - FreeBSD' bash "$packager" desktop
expect_failure 'The artifact is not an ELF executable' \
  "${base[@]}" CARGO_BUILD_TARGET= CMB_FIXTURE_TYPE=REL bash "$packager" cli
expect_failure 'bridge-cli must not require graphics libraries' \
  "${base[@]}" CARGO_BUILD_TARGET= CMB_FIXTURE_GRAPHICS=1 bash "$packager" cli
expect_failure 'bridge-relay must not require graphics libraries' \
  "${base[@]}" CARGO_BUILD_TARGET= CMB_FIXTURE_GRAPHICS=1 bash "$packager" relay
expect_failure 'Usage on Linux' \
  "${base[@]}" CARGO_BUILD_TARGET= CMB_FIXTURE_SYSTEM=Darwin bash "$packager" cli
expect_failure 'compiled desktop product identity' "${base[@]}" CMB_FIXTURE_PRODUCT_VERSION=0.0.0 bash "$packager" desktop
printf 'Linux packaging fixtures passed\n'
