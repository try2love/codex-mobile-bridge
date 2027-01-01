# Agent Note: Linux Codex 私有控制链接 owner 核验

Status: implemented

## Problem

Linux Codex app-server 在 `app-server-control.sock` 使用当前用户私有目录内的符号链接指向 Unix socket。Rust owner proof 原先拒绝任何 socket 符号链接，导致目标 Linux Codex 的只读 Observe、模型目录及需要 owner proof 的精确 stop 均不可用，即使 socket peer 是当前选中的 Codex 进程。

## Decision

Linux runtime owner proof 仅接受命名为 `app-server-control.sock`、属于当前 UID、位于非链接且不被组/其他用户写入的 canonical 目录中的最终控制链接。链接必须直接解析到一个位于 canonical 私有目录中的真实 Unix socket；目标 socket 属于当前 UID，权限不向其他用户开放。证明记录链接 inode/UID/mode/解析目标/链接父目录身份，以及 socket inode/UID/mode/目标父目录身份，并在连接后复核整组身份。实际连接使用已解析的 canonical socket 路径；既有 `SO_PEERCRED`、四组 UID、启动时间、选中可执行文件 device/inode 与 serverInfo home 核验保持不变。普通 canonical socket 仍沿原路径验证。

该规则为 [Rust WSL Codex 精确停止](../feature/2026-12-19-rust-wsl-codex-stop.md)提供 Linux 目标 owner 前置证明，不放宽桌面管理 IPC 边界。

## Alternatives considered

- 拒绝所有符号链接能避免路径重定向风险，但同时拒绝 Codex 实际使用的受限控制链接，远端读取与 stop 永久失败。
- 对原路径直接使用 `metadata()` 跟随链接更改最少，却无法核验链接自身和控制目录，也无法发现连接前后的链接/目标替换。
- 接受任意最终 socket 链接可能连接其他用户或不安全父目录，因此只支持正确命名、当前用户拥有且两端父目录都私有的控制路径。

## Testing

Linux 合成 Unix listener 测试验证安全符号链接仍返回正确 peer PID，并拒绝普通别名、悬空链接、非 socket 目标、组可写目标目录、宽松 socket 权限和组可写链接目录。WSL ext4 `bridge-platform`/`bridge-codex` owner proof 单测通过。获准主机 `10.17.24.100` 的只读核对发现控制入口为当前用户 `0777` 符号链接，解析目标是当前用户 `0600` socket，目标父目录权限 `0700`。修复后的 v5 helper 握手及 100 项只读会话列表通过，但 Observe 与模型目录仍为 unavailable；进一步只读比对确认 socket peer 的 Codex 可执行映像与 home 当前 `packages/app-server-daemon/current/bin/codex` 选中映像不一致，owner proof 按预期拒绝连接。没有重启 Codex、运行 stop 或其他写 RPC；测试上传的两个摘要目录和本次创建的私有状态数据库均已清理，未触碰现有会话资料。

## Consequences

Linux Codex 正常的私有控制链接可在完整检查链下接受，不会仅因 symlink 常态阻断 helper。检查同时绑定原始 link、link parent、canonical socket target 和 target parent，替换目标会导致 pre/post owner 比较失败。当前获准主机仍因实际 Codex daemon 映像与当前选中包不一致而 fail closed；不自动切换到另一个包，也不通过重启会话来制造可验收条件。需要兼容其他 Codex 控制链接命名或不同 runtime 目录权限时，必须新增明确证据和测试；不能退化为跟随任意 symlink。
