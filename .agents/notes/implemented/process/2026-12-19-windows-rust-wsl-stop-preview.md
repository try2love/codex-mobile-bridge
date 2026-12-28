# Agent Note: Windows Rust WSL stop 预览安装与只读验收

Status: implemented

本篇所述 Windows WSL stop 与 Gateway HTTP smoke 属于 2026-12-19 同进程预览的历史验收。当前 Tauri 桌面不承载 Gateway，因而不提供该桌面 Gateway 路由；Linux `bridge-cli` 是唯一服务入口，见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。下文包、helper、listener 与现场检查数据原样保留为当时证据。

## Problem

WSL stop、版本 5 helper、Linux Codex owner proof 和回执安全改动需要进入用户可观察的 Windows 预览；同时需区分包安装、同进程 Gateway 运行、Magpie/CC Switch 合成兼容和真实 provider/app-server 端到端证据。

## Decision

使用工作树 `refactor/rust-tauri` 构建 Windows x64 完整预览包，ZIP SHA-256 为 `47d0af89c195da851a3d9a6a3acf43ccc95dde4d8e8a175240502e12a7b6e895`，包内 Linux x64 `bridge-remote` SHA-256 为 `c45717948ce22f226a88d73832642804ddcb5f6bc4e6eb11b7c0d2afdfb8d741`。安装事务 `.local/windows-preview/20261219-205721-273/record.json` 状态为 `installed`，覆盖备份保留在事务目录。更新前按绝对镜像路径核验并关闭唯一 Bridge PID `50704`；未停止 Codex、Magpie、CC Switch、WSL 或 SSH 远端进程。

安装后启动 Bridge PID `45288`，通过事务 manifest 校验 6 个 payload，Gateway listener PID 与 Tauri PID 一致，并只绑定 `127.0.0.1:8787`；匿名 `GET /api/auth` 返回 HTTP 200。用户可在概览看到网关运行中和本机网页地址。安装目录不含 Python runtime 或 `bridge-gatewayd.exe`。

## Existing decisions reviewed

- [桌面内嵌 Gateway](../architecture/2026-12-19-rust-desktop-embedded-gateway.md)和[桌面退出与 Linux CLI 服务控制](../architecture/2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)：这些决定描述本篇验收时的桌面拓扑；当前桌面边界由[本机命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)取代，不承载 Gateway 或 HTTP。Linux CLI 的脱离终端服务控制仍有效。
- [WSL Codex 精确停止](../feature/2026-12-19-rust-wsl-codex-stop.md)和[Linux Codex 私有控制链接核验](../bug-fix/2026-12-19-linux-codex-control-symlink-owner.md)：Windows 包含精确 stop writer，但真实 WSL/helper owner 仍需现场核验；失败时不回退旧连接路径。
- [Rust 原生模型目录兼容 CC Switch 与 Magpie](../architecture/2026-12-17-rust-codex-native-model-catalog.md)：fixture 通过不代表活动 profile 的 Gateway/app-server 端到端兼容。

## Alternatives considered

- 不更新安装版可以避免关闭运行中的 Bridge，但不满足用户明确的原位替换和 Windows 优先观察要求。
- 为了让真实 app-server 通过 owner proof 而重启/降级远端 Codex daemon 会干扰用户会话并绕过当前映像身份约束，因此明确不做。
- 以 Magpie 本机 `/v1/models` 的成功结果代表 Rust Gateway 兼容会夸大证据；Bridge 当前保持未登录，且真实 Codex owner 未连接，因此只记录为 Magpie 服务可用。

## Testing

- Linux ext4 `cargo test --offline --locked --workspace`、`cargo fmt --all -- --check`、Clippy `--workspace --all-targets -- -D warnings -A dead_code` 通过；Windows `cargo check --locked --target x86_64-pc-windows-msvc --workspace` 通过。
- `npm run verify-notes`、`git diff --check` 与 `node scripts/check-rust-boundaries.cjs` 通过。
- 新包安装与 listener 通过实机验证。Windows 本机 Magpie 进程在 loopback `127.0.0.1:3425`，只读 `GET /v1/models` 返回 13 项；没有向 Magpie 写入配置或请求真实消息。
- Windows 本机未观察到 CC Switch 进程；CC Switch 活动 profile 仅由 `bridge-codex` 合成目录测试覆盖。获准主机 `10.17.24.100` 上，版本 5 helper 握手和 100 项 List 通过；Observe 和 Magpie `ModelCatalog` 因 Codex socket peer image 与当前选中 app-server image 不一致而 unavailable。没有重启 Codex；测试上传的 helper cache 和本次生成的私有回执目录已清理。
- 当时安装的 Tauri 预览显示 Gateway 运行中、Codex 与 Claude Code 尚未连接；Bridge 匿名探针未登录。该界面与 listener 状态均为历史证据，不是当前桌面能力。故当时 Windows Gateway 的 CC Switch/Magpie app-server 模型路由与真实 WSL stop **尚未端到端验收**。

## Consequences

当时用户可观察到安装的 Rust/Tauri 桌面和本机回环 Gateway；该预览与同进程生命周期测试不代表当前 Tauri 继续提供服务。测试证明当时的包和 Magpie 自身 loopback 模型目录可读，不证明 Bridge 已登录、Codex owner 已核验、provider 配置已经由 Gateway 读取，或真实 WSL stop 已生效。当前桌面不承载 Gateway；CC Switch、Magpie 服务和远端 daemon 的其余验收仍须按当前 Linux CLI/旧客户端能力边界分别处理，不得通过旧 Python fallback 或自动重启来掩盖。
