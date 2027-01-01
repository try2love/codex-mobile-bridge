# Agent Note: Claude 归档能力由本机原生验收登记

Status: implemented

## Problem

文件归档会移动 Claude 原生会话文件，因此仅判断 JSON 格式或版本号不足以证明原生选择器隐藏与恢复行为。此前两条精确二进制摘要来自真实验收，保护有意义，但每次 CLI 升级需要重新修改网关代码。把它们移入配置文件仍是维护允许表，不能满足独立升级要求。

## Decision

`file_archive.supported` 只读取所选配置目录的私有 `bridge-capabilities/file-archive.json`。凭据绑定主机、用户、配置路径及设备/inode、平台、原生程序路径及文件代际、动态 SHA-256 和验证器修订。程序替换、主机或配置变化、验收项缺失、记录非私有或经过符号链接均使能力不可用。没有记录时不执行 CLI、不添加记录、不影响普通聊天和历史读取。远端 worker 显式使用选中的配置目录，不误用 SSH shell 的默认目录。

[Rust 验证器](../process/2026-12-24-native-helper-and-plugin-tools.md)创建独立 HOME、Claude 配置、项目和随机命名的合成会话，先验证网络及隔离目录外文件被操作系统阻断，再启动原生 `--resume` 选择器。归档前、归档后和恢复后三个阶段都检查当前项目与全部项目。当前项目和另一个项目各保留独立控制会话，防止把空白界面或未切换列表当成成功。检查以重绘后的 VT 屏幕为准。标题、当前控制会话与退出提示需同时可见，加载中继续等待。最后核对原 JSONL 字节及原生程序身份。

Linux 的 bubblewrap 将所有工具和测试目录映射到 `/run/bridge-archive`。沿用宿主绝对路径会在隔离环境重建可列出的主目录，使隔离预检失效。程序代际中的修改和状态变化时间使用自 Unix 纪元起的完整纳秒数。只保存秒内纳秒会漏掉相差整数秒的变化，旧读取器也会拒绝回执。

原生进程只接收切换项目视图和取消键，不选择会话、不输入提示词。macOS 使用系统 sandbox-exec，Linux/WSL 使用已安装的 bubblewrap 和独立用户、进程、网络及文件挂载命名空间；缺少隔离工具或探测失败时停止，不回退到非隔离运行。Windows 没有验证器，不自动开放。测试子进程有独立生命周期，清理仅针对本次创建的进程，不清查或结束真实任务。

只有同一验收调用成功且显式指定 `--record` 才保存凭据。默认只生成项目临时证据。凭据是本机受信验证流程的结果，不是发布者签名，也不承诺抵御拥有相同用户全部权限的恶意进程。普通扫描不会凭当前程序的自报版本或邻近 JSON 自我发放能力。

## 使用与迁移

在 Linux 源码根目录指定实际原生程序和配置目录。macOS 沙箱的 Rust 入口待原生复验，现有 `scripts/verify-claude-archive.py` 保留给该平台。

```sh
cargo run --locked -p bridge-tools --bin verify-claude-archive -- \
  --binary /absolute/path/to/claude \
  --work-dir .tmp/claude-archive-acceptance \
  --config-dir /absolute/path/to/selected/claude-config --record
```

不指定 `--record` 时可以先验收而不写目标配置。验收不读取目标配置的内容，只核对目录身份；临时测试资料与实际账号隔离。不要使用真实会话充当夹具。macOS 的 `CLAUDE_CODE_TMPDIR` 同时指向隔离临时目录，不能只设置普通 TMPDIR，否则原生程序仍会尝试共享 `/tmp/claude-<uid>`。

首次使用新实现需要在目标机生成一次凭据，原允许表不会自动转化为本机证明。CLI 更新后重新验收，无需发布网关或人工补指纹。Linux/WSL 不能复制 Mac 凭据；未完成目标机验收时只关闭文件归档和恢复能力。原进程清查、会话关闭、文件边界、归档原子操作及恢复检查均保留。

## Verification

本机已安装的 Claude 2.1.292 在真实操作系统沙箱下通过三个阶段的六个选择器检查：当前/全部项目可见、隐藏、恢复，合成记录原字节一致；真实主目录和隔离目录外哨兵无法读取，父进程监听的网络端口不可达。生成的凭据只安装在项目 `.tmp/connector-fingerprints-20261209/claude-receipt-fixture`，实际产品配置未改动。消费者随后接受该凭据。

WSL Debian x64 的 Claude Code 2.1.358 在 bubblewrap 中通过三阶段、六个原生选择器检查，连同隔离和字节保真共八项。旧版 `file_archive.supported` 在同一临时配置中接受 Rust 的 `--record` 回执。凭据验证覆盖程序替换、不同主机与配置、验证器修订、非私有及符号链接记录。Windows 归档写入仍关闭。

Claude 套件 544 项中 535 项通过、7 项按既有条件跳过，另有 2 项 `test_claude_zero_turn` 的连接初始化失败。针对修改前 `8a6c2549` 的隔离源码对照，两项同样在 `desktop.connected` 断言失败；本轮没有修改该连接逻辑。归档与能力凭据 47 项、验证器 4 项及远端用例定向回归通过，资源清单与模块边界检查通过。未将存在既有失败的套件描述为全绿。

## Alternatives considered

- 把两条摘要搬到 JSON：保留原保护但仍需要随升级补允许表，不采用。
- 只调用 `--version` 或检查文件格式：成本低，但不能证明原生选择器隐藏与恢复，不采用。
- 每次列表读取自动运行验收：可自动发现新版本，但扫描会启动 CLI 和创建实验文件，违背被动读取约束，不采用。
- 仅凭环境变量声称隔离：能绕过系统工具限制，但不能保护真实账号、任务及网络，拒绝降级。

## Consequences

生产客户端代码不再包含精确二进制摘要常量。代价是首次迁移和 CLI 更新后需要一次显式本机验收；没有凭据时不会把过去其他主机的结果外推为当前能力。既有运行中的网关及原生程序没有替换、重启或改变配置。

## 记录审计

- [原生会话归档](../bug-fix/2026-10-26-native-session-archive-feedback.md)：部分取代其精确二进制允许表，原归档格式、进程检查和历史验收事实保留。
- [确认后归档](../feature/2026-10-27-confirmed-disconnect-archive.md)：部分重叠，原生任务及明确断开授权不变。
- [原生版本兼容](../bug-fix/2026-11-14-native-version-compatibility.md)：后续决定；原生版本只能标识候选，文件归档仍需独立行为证据。
- [来源与能力分离](2026-12-09-client-provenance-and-capabilities.md)：本篇承担 Claude 能力凭据部分。

官方依据：[CLI reference](https://code.claude.com/docs/en/cli-reference)、[Environment variables](https://code.claude.com/docs/en/env-vars)、[bubblewrap](https://github.com/containers/bubblewrap)。这些文档说明调用与隔离方式，不能替代实际原生验收。
