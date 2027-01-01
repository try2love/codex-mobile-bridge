#!/usr/bin/env bash
set -euo pipefail

if [[ ( $# != 2 && $# != 3 ) || ! -f $1 || ! -x $1 || -L $1 ]]; then
  echo 'Usage: bash scripts/package-rust-helper.sh BINARY RESOURCE_DIRECTORY [hosted]' >&2
  exit 1
fi
binary=$1
directory=$2
executable=bridge-remote
limit=268435456
protocol=''
if [[ $# == 3 ]]; then
  [[ $3 == hosted ]] || { echo 'Unsupported helper kind.' >&2; exit 1; }
  executable=bridge-codex-hosted
  limit=134217728
  protocol='  "protocol": "cmb-codex-hosted/1",'
fi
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
for file in "$executable" "$executable.manifest.json"; do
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
    rm -f "$stage/$executable" "$stage/$executable.manifest.json"
    rmdir "$stage"
  fi
}
trap cleanup EXIT
install -m 755 "$binary" "$stage/$executable"
digest=$("${hash[@]}" < "$binary" | cut -d ' ' -f 1)
size=$(wc -c < "$binary" | tr -d '[:space:]')
if [[ ! $digest =~ ^[0-9a-f]{64}$ || $size -lt 1 || $size -gt $limit ]] || ! cmp -s "$binary" "$stage/$executable"; then
  echo 'Invalid helper size or copy mismatch.' >&2
  exit 1
fi
cat > "$stage/$executable.manifest.json" <<MANIFEST
{
  "formatVersion": 1,
  "version": "$version",
$protocol
  "platform": "$platform",
  "architecture": "$architecture",
  "executable": "$executable",
  "sha256": "$digest",
  "size": $size
}
MANIFEST
chmod 644 "$stage/$executable.manifest.json"
mv -f "$stage/$executable" "$stage/$executable.manifest.json" "$directory/"
[[ $("${hash[@]}" < "$directory/$executable" | cut -d ' ' -f 1) == "$digest" ]] || exit 1
printf 'Verified helper %s %s %s %s\n' "$platform" "$architecture" "$version" "$digest"
