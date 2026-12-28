# Agent Note: Linux Ratatui 首次运行导入旧 Profile

Status: implemented

## Problem

Linux `bridge-cli` 使用独立的 `bridge-cli-preview` 私有资料目录，但用户此前可能已用旧 Electron/Python 客户端设置 Codex 目录、HTTP 端口、LAN 地址、登录用户名/密码和语言。直接新建 Profile 会丢失这些基础设置；直接复用旧目录或复制全部 Gateway 资料则会让 Rust 与旧版写同一资料，并带入仍未迁移的账号、凭据、绑定、历史、通知和运行记录。

## Decision

首次交互式 CLI 发现 Rust `Directory` 尚未配置时，从有效 `$XDG_CONFIG_HOME`（默认 `$HOME/.config`）下的 `codex-mobile-bridge-desktop/bridge-location.json` 检查旧 `dataDir`。后台 worker 不读取该 pointer。Storage resolver 对旧用户资料目录、pointer 普通文件和目标目录分别执行非链接、类型、文件大小、绝对路径和身份复核；旧目录缺失、pointer 不存在、相对路径或损坏、链接或目标缺失时都不导入。

Ratatui 首先显示来源目录和导入范围的独立确认屏：Y 才调用已有 `migrate_legacy_profile()`，N/Esc 跳过后进入普通 Rust Setup。用户等待期间再读取同一 pointer 并比较规范化源目录；pointer 改变或验证失败时不写 Rust Profile，回到新建设置并说明旧资料保留。迁移只读取旧 Gateway `config.json`、`desktop.json` 和 `ui-language.json`，仅导入 Codex home、port、LAN 私网 IPv4、language、username/session hours 与受支持的 PBKDF2 verifier；自动启动关闭。旧目录原样保留，Rust Profile 继续单独写入 `bridge-cli-preview`。账号、凭据库、绑定、历史、通知、客户端/Harness/ZCode 设置和 Gateway 运行记录不导入。

本决策复用[Windows Electron Profile 到 Rust 资料迁移](../architecture/2026-12-20-rust-desktop-profile-migration.md)的现有字段契约。共用 storage 函数 `legacy_data_dir_from_config_root()` 也由 Tauri 迁移路径调用，防止 Linux CLI 和桌面版解析旧 pointer 的边界分叉；Tauri 继续显式传入其用户配置根目录。此改动不改变 Linux `bridge-cli` 文件锁/pidfd 生命周期，也不让后台 worker 接管或迁移旧资料。

## Alternatives considered

- **复制整个旧目录** — 可最大化表面兼容，但会混入 Python Gateway 与未迁移秘密、历史和运行状态，并可能形成两个写入者，因此拒绝。
- **首次启动静默迁移** — 可减少设置步骤，但未经同意就读取旧资料并保留旧 Gateway 登录密码作为 Rust 登录 verifier，因此改为本机终端显式 Y/N 确认。
- **忽略旧位置并让用户手动重填所有基础设置** — 迁移代码最少且旧资料仍可人工检查，但不必要地丢失已支持的字段，因此只导入明确白名单。

## Consequences

Rust CLI 首次运行可显式选择沿用受支持的基础 Profile，同时保留旧安装和旧资料供回滚。代价是 CLI 在首次交互前读取一个经过边界校验的旧 pointer；用户确认后才导入，验证失败时不自动选新旧资料目录或写旧目录。基础 Profile 导入不表示账号、凭据、绑定、历史、通知、provider 或桌面安装链已迁移；正式 Python/Electron 退役仍需后续 Rust 能力对等验收。

## Verification

- Linux ext4 `bash scripts/cargo-linux.sh test --locked --offline -p bridge-storage -p bridge-cli`：CLI unit 8/8、interactive setup PTY 4/4、storage 73/73 通过。Storage 合成测试覆盖 pointer 缺失/有效/损坏、相对 `dataDir`、目标不存在及链接 pointer/旧用户资料目录/目标拒绝，并保留原 Profile 白名单迁移源文件不变测试。
- Ratatui fixture 验证 prompt 明示迁移范围与来源，Y 产生 Confirm action，N/Esc 产生 Skip action；CLI skip 不配置 Rust Profile 且旧源文件不变。另一合成测试在 prompt 后将 pointer 从 source A 改到 B，确认时 CLI 回到 Setup、拒绝迁移且两边文件字节都不变。测试只用 tempfile 目录，不读取真实 `$XDG_CONFIG_HOME`、旧用户资料或 daemon。
- 后续完整 Linux package/install、真实终端手动 Y/N 流程、旧 Python Gateway 在用户等待时持续写源的并发现场，以及全量旧账号/历史迁移仍未验收。
