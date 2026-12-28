#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 2 || ! -f $1 || ! -x $1 || -L $1 ]]; then
  echo 'Usage: bash scripts/package-rust-helper.sh BINARY RESOURCE_DIRECTORY' >&2
  exit 1
fi
binary=$1
directory=$2
case $(uname -s):$(uname -m) in
  Linux:x86_64) platform=linux; architecture=x86_64; hash=(sha256sum) ;;
  Linux:aarch64) platform=linux; architecture=aarch64; hash=(sha256sum) ;;
  Darwin:x86_64) platform=macos; architecture=x86_64; hash=(shasum -a 256) ;;
  Darwin:arm64) platform=macos; architecture=aarch64; hash=(shasum -a 256) ;;
  *) echo 'Unsupported native helper platform.' >&2; exit 1 ;;
esac
version=$(sed -n '/^\[workspace\.package\][[:space:]]*$/,/^\[/s/^version = "\([^"]*\)"[[:space:]]*$/\1/p' Cargo.toml)
if [[ ! $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo 'Cannot read the workspace helper version.' >&2
  exit 1
fi
[[ ! -L $directory ]] || { echo 'Linked helper destination.' >&2; exit 1; }
mkdir -p "$directory"
for file in bridge-remote bridge-remote.manifest.json; do
  destination="$directory/$file"
  if [[ -L $destination || ( -e $destination && ! -f $destination ) ]]; then
    echo "Invalid helper export destination: $destination" >&2
    exit 1
  fi
done
directory=$(cd "$directory" && pwd -P)
stage=$(mktemp -d "$directory/.helper.XXXXXXXX")
cleanup() {
  if [[ $stage == "$directory"/.helper.???????? && -d $stage && ! -L $stage ]]; then
    rm -f "$stage/bridge-remote" "$stage/bridge-remote.manifest.json"
    rmdir "$stage"
  fi
}
trap cleanup EXIT
install -m 755 "$binary" "$stage/bridge-remote"
digest=$("${hash[@]}" < "$binary" | cut -d ' ' -f 1)
size=$(wc -c < "$binary" | tr -d '[:space:]')
if [[ ! $digest =~ ^[0-9a-f]{64}$ || $size -lt 1 || $size -gt 268435456 ]] || ! cmp -s "$binary" "$stage/bridge-remote"; then
  echo 'Invalid helper size or copy mismatch.' >&2
  exit 1
fi
cat > "$stage/bridge-remote.manifest.json" <<MANIFEST
{
  "formatVersion": 1,
  "version": "$version",
  "platform": "$platform",
  "architecture": "$architecture",
  "executable": "bridge-remote",
  "sha256": "$digest",
  "size": $size
}
MANIFEST
chmod 644 "$stage/bridge-remote.manifest.json"
mv -f "$stage/bridge-remote" "$stage/bridge-remote.manifest.json" "$directory/"
[[ $("${hash[@]}" < "$directory/bridge-remote" | cut -d ' ' -f 1) == "$digest" ]] || exit 1
printf 'Verified helper %s %s %s %s\n' "$platform" "$architecture" "$version" "$digest"
