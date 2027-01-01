# Agent Note: Rust Windows WSL 运行发行版探测

Status: implemented

## Problem

Rust Gateway 当前尚未接入 WSL 会话，但后续 WSL 请求必须先确认目标发行版仍在运行。将 WSL 命令与输出解码散落在 API 层会模糊平台职责；把命令失败、超时或乱码解释为空清单又会错误地报告“没有 WSL 会话”。

## Decision

`bridge-platform` 提供 Windows 专用的异步 `running_distributions()`，只执行 `wsl.exe --list --running --quiet`，stdin/stderr 关闭、隐藏控制台并在 8 秒超时后终止子进程。调用不使用 `--distribution`、`--exec` 或 `--user`，因此该探测本身不会启动发行版。非零退出、超时、无效 UTF-8/UTF-16LE、超限输出、无效名称或重复名称均返回错误；只有成功且空输出才表示当前没有运行的发行版。

WSL 输出解析独立为 `parse_running_distribution_output`，兼容 UTF-16LE 与带 BOM 的 UTF-8。此能力是后续 WSL 只读路由的运行态前置条件，不单独开启 `/api/clients` 的 WSL 能力，也不表示随后的 WSL invocation 已解决检查与调用之间的停止竞态。固定 distro/user/`CODEX_HOME` 与旧 HostId 的持久化契约见[WSL 目标身份登记](2026-12-18-rust-wsl-target-registry.md)。现有被动读取约束继续见[Codex 页内统一 WSL 接入](2026-10-24-codex-wsl-unified.md)；整体 Rust 目标见[Rust + Tauri 网关迁移](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)。

应用管理的 `POST /api/clients {action:"scan-wsl"}` 只返回该清单中的发行版名称，不逐个调用 `wsl.exe --distribution`，不读取 `/etc/passwd`，不推断 Linux 用户或 Codex home，也不写入登记。成功空清单与探测失败分别表示“没有运行发行版”和“状态未知”；失败由 API 保持为 `503`。用户之后显式填写目标身份并确认登记，才调用 helper 验证目录。该验证仍存在运行列表检查后发行版停止的竞态，不能宣称扫描或登记绝对不会启动发行版。

## Alternatives considered

在 Gateway handler 中直接调用 `wsl.exe` 能少一个适配器，但会把平台进程生命周期和 Windows 输出编码耦合进 HTTP 路由，因此将探测归入 `bridge-platform`。只按 UTF-8 读取输出实现更简单，但 Windows WSL 命令常返回 UTF-16LE，解码失败后不能把目标伪装为空清单，因此解析器显式支持两种编码并对其余格式失败关闭。

## Consequences

Gateway 与 transport 可复用同一严格的运行发行版来源，而不是自行猜测状态；错误保持“未知”，不会变成空会话列表。应用管理扫描也只展示运行发行版，让用户明确选择后填写 Linux 用户和已有 `CODEX_HOME`。代价是扫描不发现配置用户、不确认 Codex home/helper，也不能消除显式 helper 验证前的停止竞态。

`cargo test --locked --offline -p bridge-platform` 的 10 项 Linux 单测通过，覆盖 UTF-16LE/UTF-8 BOM、空清单、截断、非法编码、重复名称、参数样式名称与输出上限；Windows x64 MSVC `cargo check` 编译平台专属运行命令。该证据证明解析与编译，不代替 Windows `wsl.exe` 原生运行验收。
