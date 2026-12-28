# Agent Note: Rust Claude 已归档历史只读发现

Status: implemented

## Problem

Rust Claude CLI reader 目前只扫描 `<profile>/projects/*/*.jsonl`。Python 的只读 Claude 列表还会发现 Bridge 已验证归档到 `<profile>/bridge-archives/<native UUID>/<native UUID>.jsonl` 的会话；Rust 缺少这部分会隐藏用户历史。归档不是普通的移动文件：清单绑定原 profile 的规范路径、UID、device/inode、主机 domain、项目目录和事务 phase，并要求归档文件存在且原文件缺席。若把目录名或 JSONL 文件单独当作归档凭据，可能把复制、冲突或中断事务误报为有效历史。

## Decision

`bridge-claude` 只读 store 扫描活动项目与已验证归档。归档清单最多读取 64 KiB，并必须是对象、`schema=1`、规范 native UUID、匹配完整 profile identity、单一 project 路径组件及 `phase=archived`。Profile identity 绑定 canonical `configDir`、有效 UID、profile device/inode 与 host domain；`bridge-platform::local_archive_domain` 为 Linux 校验 `/etc/machine-id` 格式，为 macOS 计算 `IOPlatformUUID` 的 SHA-256。Windows 与不可验证主机不读取归档 transcript，但仍保留普通活动历史。

Unix archive reader 通过 `bridge-platform::secure_fs` 使用 descriptor-relative `openat` 并逐层拒绝符号链接；同一组已打开目录句柄用于核验清单、项目目录、原 transcript 缺席及归档 transcript。POSIX 原语留在 platform crate，provider 不直接依赖 libc。归档 bundle、JSONL 与原 profile 必须归当前 UID 且位于同一文件系统。列表/详情记录文件长度、修改时间和 Unix device/inode，不扫描完整文件摘要；分页仍经现有版本绑定游标。摘要与历史读取都重新验证归档清单和已打开文件身份。

`restored` 清单不产生归档行；`preparing`、缺失/损坏/超大清单、身份不匹配、原 transcript 冲突、符号链接、非普通文件、owner 或 device 不符均保留原 native UUID 的 `archiveIncomplete` 占位并将 `complete=false`。占位不读取 transcript，不合成 cwd/标题，不允许详情访问；若同 UUID 活动项目存在，保留活动项目并将列表标记不完整，不创建重复 ID。其他有效会话继续列出。

前端让 incomplete 占位在归档筛选关闭时仍可见，禁用打开、菜单、置顶和活动状态；`open()` 对已知 placeholder 直接拒绝。Claude list/detail URL 与既有历史 DTO 保持兼容，仅新增 `archiveIncomplete` 标记；归档写入、发送、停止、恢复和审批能力保持关闭。此改动不修改 Claude 文件、manifest 或真实 profile。

## Consequences

用户可以在 Rust Gateway 中继续浏览有效归档历史，同时损坏或搬移的 archive 不会悄悄消失为完整列表，也不能通过 placeholder 打开 transcript。只读 reader 不迁移原生 archive writer；Windows 仍显示不完整占位而非放宽 host identity。macOS host identity 与原生 UI 行为尚未在真实设备验证；本地合成 fixture 不替代原生平台验收。

回归：WSL Linux `cargo test --locked -p bridge-claude -p bridge-gateway -p bridge-platform` 122 项通过，`cargo clippy --locked -p bridge-claude -p bridge-gateway --lib -- -D warnings` 通过；Windows `cargo test --offline -p bridge-claude` 6 项通过，Windows Clippy、Rust 架构边界检查通过；`tests/desktop-sessions-ui.test.cjs` 281 项通过。notes verifier 523 篇通过。测试只使用临时 profile 和合成 domain，不读取真实 Claude profile、machine-id 或 IORegistry。

## Alternatives considered

1. 只检查 archive JSONL 是否存在：拒绝，无法区分项目身份、复制清单、恢复 phase 和同时存在的原始记录。
2. 把归档文件移回 `projects/`：拒绝，list 必须是只读，不得改动 Claude 数据。
3. 复用 Python `file_archive.py`：拒绝，违背 Rust 不调用 Python 的目标；Rust 仅移植读取所需的 manifest/state 验证子集。
4. 迁移 archive/unarchive 写操作：暂不包含。它需要跨平台可信 host identity、原生 Claude writer census、完整 sidecar restore、持久事务与真实原生选择器验收，必须另行决策，不能因历史显示而开放写入。

## Risks

相关决定：[Claude 本机归档能力凭据](../architecture/2026-12-09-claude-native-archive-capability.md)只控制 Python 原生 writer 的资格，不代表 Rust 打开 archive 写入；[Claude 文件归档行为契约](../bug-fix/2026-10-26-native-session-archive-feedback.md)持有损坏记录占位与原始 UUID 规则；[Rust Claude 只读历史](2026-12-19-rust-claude-readonly-history.md)记录活动 JSONL 与公共 list/detail wire。
