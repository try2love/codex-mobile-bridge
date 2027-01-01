# Agent Note: Windows Rust/Tauri live 控制预览原位替换

Status: implemented

## Problem

本轮把本机 Codex 的显式恢复、文本发送、精确停止、native 审批/异步问题读取与回应、live 请求失效刷新、owner-scoped 模型设置以及 Claude CLI 只读历史接入了 Tauri 命令宿主。只有替换实际 Windows 安装并确认包没有重新引入 Gateway，用户才能观察到这组命令与桌面退出边界；真实 Codex owner 当前不可用，不能把合成测试写成真实会话验收。

## Decision

按事务安装流程重建 Windows x64 Rust/Tauri 预览包，停止并替换固定安装目录中旧的 Bridge 进程，随后从该目录重新启动新 EXE。安装前后只操作 Bridge 自身，不停止 Codex、CLI、CC Switch、Magpie、SSH/WSL 目标或真实会话。包清单继续只包含桌面 EXE、许可证和说明文件；桌面不绑定 HTTP、不启动 Gateway、不创建 Bridge 管理命名管道或 Unix socket。Linux `bridge-cli` 的独立服务入口不受本次安装影响。

## Artifacts

- 版本：`0.1.0`
- ZIP SHA-256：`5b9564d4b7f0dd63843a59944bd623f2bbf34bbc9172910af1dc4fed274b62f7`
- 安装 EXE SHA-256：`1df240acc4fd2d8f7ceb0ad3dbcf54b0a69e6dfd094b94a62a327b3d5ba15baf`
- 安装事务：`.local/windows-preview/20261220-111103-152/record.json`
- 构建包目录：`.local/windows-preview/20261220-110953-182/package`
- 安装目录：`C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge`

本次 Tauri 本机 Git 命令切片重新打包并原位替换：ZIP SHA-256 `36874ab8b52ab0313edb2feb198417cb818e2ac8757d5fa6d10e27f965ecbab7`，安装 EXE SHA-256 `8f2ec5fad548c9973ff58fd5dea2bafa1fd3a5d3eea236d9e1423ed9942a14a2`；包目录 `.local/windows-preview/20261220-114215-725/package`，事务 `.local/windows-preview/20261220-114315-592/record.json`。原安装 Bridge PID `50124` 已按授权停止，未停止 Codex、CC Switch、Magpie、SSH/WSL 或真实会话；新安装 PID `51572` 正在运行。

本机工作区命令切片再次打包并原位替换：ZIP SHA-256 `8f962ddba36a70b87f633003ba8c66f6e62fc073b4f64d219181f63fe8e9d5f8`，安装 EXE SHA-256 `96b252ce93710a8c0dfe36ec13aed7200b1dfb3b8a1380d415afb871731e19a8`；包目录 `.local/windows-preview/20261220-121006-250/package`，事务 `.local/windows-preview/20261220-121034-859/record.json`。原安装 Bridge PID `51572` 已按授权停止，未停止 Codex、CC Switch、Magpie、SSH/WSL 或真实会话；新安装 PID `9592` 正在运行。

活动 profile 只读诊断切片再次打包并原位替换：ZIP SHA-256 `7b48cb902887e7ff001cc8943feb592dcbe638ca5568161a8b68c62d21bc201e`，安装 EXE SHA-256 `5b526996630b8ec6d1bca57f9359e0617fce336d94ec750152cdf832b2a54d4c`；包目录 `.local/windows-preview/20261220-123338-516/package`，事务 `.local/windows-preview/20261220-123420-619/record.json`。原安装 Bridge PID `9592` 已按授权停止，未停止 Codex、CC Switch、Magpie、SSH/WSL 或真实会话；新安装 PID `53316` 正在运行。

Tauri Codex Skill 只读目录切片再次打包并原位替换：ZIP SHA-256 `513f60d91e96be1414150f6e545dae080269f69575e87c9e1affb0b7c2fe06f4`，安装 EXE SHA-256 `d5123e74b5f59fb177ee1a087100640907619518c29236f11e0fabba2f987212`；包目录 `.local/windows-preview/20261220-130103-900/package`，事务 `.local/windows-preview/20261220-133416-694/record.json`。仅关闭固定安装目录中的旧 Bridge PID `53316`；事务状态为 `installed`，新 PID `54504` 正常运行并保留主窗口供用户观察。

Tauri 只读旧账号档案元数据切片再次打包并原位替换：ZIP SHA-256 `c0a5e1b70cd6a028882349c52129537b06d5fcbff151f09d4610ae0c8c8a9cbd`，安装 EXE SHA-256 `84510abd54e8c5856c76003db11441ee46179ff5e5f02b661ce3238a302d0ba6`；解压包目录 `.local/windows-preview/20261220-141206-900/package`，事务 `.local/windows-preview/20261220-141233-239/record.json`。仅关闭固定安装目录中的旧 Bridge PID `54504`；事务状态为 `installed`，新 PID `47644` 正常运行并保留主窗口供用户观察。

旧位置失效兼容修正重新打包并原位替换：ZIP SHA-256 `b4a16c9938f8a1305ee3891def1cdf9b1f484ba6c10557bfb8b99159ab548453`，安装 EXE SHA-256 `a65d7cae66d716635610a466bf9b705c754667a32212f9112b7b3ed57360e65e`；解压包目录 `.local/windows-preview/20261220-141903-891/package`，事务 `.local/windows-preview/20261220-141946-358/record.json`。仅关闭固定安装目录中的旧 Bridge PID `47644`；事务状态为 `installed`，新 PID `49408` 正常运行并保留主窗口供用户观察。

## Verification

- `scripts/package-rust-windows.ps1` 在 Windows x64 Release 构建成功；manifest v4 的四个 payload 摘要与 ZIP 校验和一致，包内没有 Gateway、远端 helper、Python 或 Electron 资源目录。
- `cargo fmt --all -- --check`、`cargo test --workspace`（343 passed、2 ignored）、`cargo clippy --workspace --all-targets -- -D warnings`、`node scripts/check-rust-boundaries.cjs`（12 个 workspace crate）、`npm run verify-notes`（560 notes）和 `git diff --check` 通过；Tauri 定向 Node 回归 7 项通过，包含概览显式继续、纯文本发送、审批/异步问题、live invalidation 刷新和模型设置未知结果保护。
- 事务安装状态为 `installed`，安装 EXE 摘要与 manifest 及事务记录一致。概览 live UI 版本重新启动后的 Bridge PID `50124` 版本 `0.1.0`，唯一子进程是 Microsoft WebView2，Bridge 自身没有 TCP listener。
- Git 只读 Tauri 切片重新执行 `cargo test --locked --workspace`（348 passed、2 ignored）、`cargo clippy --locked --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs`（12 个 workspace crate）、`node --test tests/rust-git-ui.test.cjs` 和 `npm run verify-notes`（561 notes）；新安装 manifest/事务摘要匹配，PID `51572` 只有 WebView2 子进程且没有 TCP listener。
- 工作区只读 Tauri 切片重新执行 `cargo test --locked --workspace`（354 passed、2 ignored）、`cargo clippy --locked --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs`（12 个 workspace crate）、`node --test tests/rust-git-ui.test.cjs tests/rust-workspace-ui.test.cjs` 和 `npm run verify-notes`（562 notes）；新安装 manifest/事务摘要匹配，PID `9592` 只有 WebView2 子进程且没有 TCP listener。
- Profile 只读诊断切片重新执行 `cargo test --locked --workspace`（357 passed、2 ignored）、`cargo clippy --locked --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs`（12 个 workspace crate）、`node --test tests/rust-profile-snapshot-ui.test.cjs tests/rust-git-ui.test.cjs tests/rust-workspace-ui.test.cjs` 和 `npm run verify-notes`（563 notes）；新安装 manifest/事务摘要匹配，PID `53316` 只有 WebView2 子进程且没有 TCP listener。
- 按要求做了 CC Switch/Magpie 兼容性只读探针：本机 `GET http://127.0.0.1:3425/v1/models` 返回 HTTP 200、JSON `data` 13 项；观察到 Magpie 进程，未观察到 CC Switch 进程。探针没有读取密钥、切换 profile/provider、调用 Tauri 写命令或发送 Codex 消息；它只证明 Magpie 服务可用，不等于当前 Tauri `codexCatalog` 已完成真实 owner 端到端验收。
- 当前现场没有可核验的 Codex app-server owner/socket；没有恢复、发送、停止、审批、切换账号/provider 或读取真实会话正文。live 命令的 owner/generation、Journal 回执和未知结果语义由 Rust 合成测试与 `bridge-codex` fake app-server 测试覆盖，不能替代真实 Windows 会话验收。
- Skill 切片后在 WSL Debian ext4 上运行 `cargo fmt --all -- --check` 与 `cargo test --locked --workspace`：381 项通过、1 项忽略。严格 Clippy 首次被 `bridge-transport::target::Wsl` 现有未使用字段阻断；`cargo clippy --locked --workspace --all-targets -- -D warnings -A dead_code` 通过，没有为此更改无关代码。
- 切片后 `node --test` 的 10 个定向桌面/Codex UI 文件共 146 项通过；`node scripts/check-rust-boundaries.cjs` 验证 12 个 crate，`npm run verify-notes` 验证 564 篇笔记，Windows 隔离安装/崩溃恢复/幂等/回滚测试通过，`git diff --check` 通过。
- 新安装 PID `54504` 窗口标题为 `Codex Mobile Bridge`，唯一直接子进程为系统 `msedgewebview2.exe`，自身没有 TCP listener；安装 EXE 摘要与已安装事务和包 manifest 一致。此次没有停止 Codex、CC Switch、Magpie、SSH/WSL 目标或真实会话，也未对当前真实 Codex owner 执行恢复、发送或其他写操作。
- 按用户授权通过 Xterminal 对 `10.17.24.100` 仅做只读探测：目标为 Linux x86_64，未发现 `cc-switch` 可执行文件或进程，Magpie 进程存在；不带认证的 `GET http://127.0.0.1:3425/v1/models` 返回 HTTP 200 和 19391 字节。远端 `$HOME/.codex/app-server-control.sock` 不存在，虽有多个 Codex 进程，未尝试连接、停止或读取会话；这只证明远端 Magpie 本机模型目录可达，不代表 Windows Tauri/CC Switch/Magpie owner 端到端兼容验收。
- 账号档案切片在 Rust `bridge-storage` 中严格投影旧 `accounts/index.json` 的非密钥字段；不会复制旧账号目录或读取 `auth.json`/`api.json`，不会信任旧 `activeId`，Tauri 页面仅显示只读档案元数据。`bridge-storage` 37 项、`bridge-desktop` 32 项定向测试和账号 UI 88 项通过；保存、导入、删除、切换、额度及其他账号写操作仍明确关闭。
- 账号切片 Windows x64 release 包构建成功，manifest 四个 payload 摘要匹配；原位安装事务状态为 `installed`。安装后 PID `47644` 窗口标题为 `Codex Mobile Bridge`，唯一直接子进程为 `msedgewebview2.exe`，无 TCP listener；EXE 摘要与包及事务记录一致。
- 额外修正确认：旧 `bridge-location.json` 指向缺失目录时，已初始化 Rust 桌面不会因迁移探测失败而启动失败；账号读取将该缺失旧目录视为空列表。修正版安装后 PID `49408` 窗口标题为 `Codex Mobile Bridge`，唯一直接子进程为 `msedgewebview2.exe`，无 TCP listener，EXE 摘要与事务及 manifest 一致。
- 修正版后在 WSL Debian ext4 上再次运行 `cargo test --locked --workspace`：387 项通过、1 项忽略；严格 Clippy 以 `-A dead_code` 通过，未修改无关的现有 WSL 字段告警。

## Alternatives considered

只构建 ZIP 而不替换安装无法验证用户入口；继续运行旧 EXE 会让用户观察不到新 Tauri action。强行关闭 Codex 或修改其资料目录可以制造 socket，但会越过用户会话边界，因此拒绝。

## Consequences

当前 Windows 安装可直接观察无 Gateway 的 Tauri 桌面及本机 live/审批命令后端；关闭桌面不会留下 Bridge 服务。重新打开必须再次显式恢复 live session，附件、项目引用、异步问题和其余 Python 客户端仍未迁移。Python/Electron 运行链尚未整体退役，不能把本次安装描述成全量迁移完成。

此前的[无 Gateway 原位验收](2026-12-20-windows-rust-desktop-no-gateway-preview.md)仍记录桌面退出、包清单和资料保持约束；本篇只补充本次 live 控制代码对应的安装摘要与现场限制。
