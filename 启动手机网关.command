#!/bin/sh
set -eu
cd -- "$(dirname -- "$0")"
if [ "$#" -ne 0 ]; then
  printf '%s\n' '此入口打开本机控制台。手机和 Web 网关请在 Linux 终端运行 bridge-cli。' >&2
  exit 2
fi
exec cargo run --locked -p bridge-desktop
