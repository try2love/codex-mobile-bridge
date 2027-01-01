#!/usr/bin/env bash
set -euo pipefail
if [[ $(uname -s) != Darwin || $# != 1 || ! -f $1 || ! -x $1 || -L $1 ]]; then
  echo 'Usage on a logged-in Mac: bash scripts/smoke-rust-macos-zcode.sh /absolute/path/to/zcode-login-native' >&2
  exit 1
fi
binary=$(cd -- "$(dirname -- "$1")" && printf '%s/%s' "$(pwd -P)" "$(basename -- "$1")")
command -v node >/dev/null
umask 077
base=$(cd /private/tmp && pwd -P)
task=$(mktemp -d "$base/cmb-zcode-login.XXXXXXXX")
cleanup() {
  if [[ -d $task && ! -L $task && $(cd -- "$task" && pwd -P) == "$base"/cmb-zcode-login.???????? ]]; then
    rm -rf -- "$task"
  fi
}
trap cleanup EXIT
mkdir -m 700 "$task/home" "$task/home/tmp" "$task/module-cache"
isolated() {
  env HOME="$task/home" CFFIXED_USER_HOME="$task/home" CMB_NATIVE_FIXTURE_HOME="$task/home" \
    TMPDIR="$task/home/tmp" "$@"
}
isolated /usr/bin/xcrun swift -module-cache-path "$task/module-cache" - <<'SWIFT'
import Foundation
import Darwin
func fail(_ message: String) -> Never {
  FileHandle.standardError.write(Data((message + "\n").utf8))
  exit(64)
}
let environment = ProcessInfo.processInfo.environment
guard let raw = environment["CMB_NATIVE_FIXTURE_HOME"] else { fail("Missing fixture home") }
let expected = URL(fileURLWithPath: raw).standardizedFileURL.resolvingSymlinksInPath().path
let directories = [NSHomeDirectory()] +
  FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).map(\.path) +
  FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).map(\.path)
guard directories.count == 3 && directories.allSatisfy({
  let path = URL(fileURLWithPath: $0).standardizedFileURL.resolvingSymlinksInPath().path
  return path == expected || path.hasPrefix(expected + "/")
}) else { fail("Foundation directories are not isolated") }
SWIFT
if ! isolated "$binary" > "$task/result.log" 2> "$task/error.log"; then
  cat "$task/result.log" >&2
  tail -n 30 "$task/error.log" >&2
  exit 1
fi
node - "$task/result.log" <<'NODE'
const fs = require('node:fs');
const assert = require('node:assert/strict');
const records = fs.readFileSync(process.argv[2], 'utf8').split(String.fromCharCode(10)).flatMap(line => {
  try { const value = JSON.parse(line); return Object.hasOwn(value, 'nativeLoginCompletion') ? [value] : []; }
  catch { return []; }
});
assert.equal(records.length, 1);
assert.equal(records[0].nativeLoginCompletion, true);
assert.equal(records[0].pageLoaded, true);
assert.equal(records[0].stage, 'completion-and-forget-verified');
assert.equal(records[0].syntheticCredentials, true);
assert.equal(records[0].realAccountUsed, false);
process.stdout.write(JSON.stringify({...records[0], profileIsolationVerified: true}) + String.fromCharCode(10));
NODE
