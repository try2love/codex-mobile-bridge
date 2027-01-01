# Agent Note: Windows Rust artifact CI

Status: implemented

## Problem

Rust Windows 的 workflow 之前只执行 workspace 编译。它没有生成可下载的 Tauri ZIP，也没有把随包 Linux x64 helper 的摘要校验、Windows 包 checksum 和隔离安装事务恢复纳入持续验证，因此 Windows 预览能否作为可重复的替换入口只能依赖本地手工记录。

## Decision

`.github/workflows/rust-client.yml` 增加独立 `remote-helper` job，在 Ubuntu x64 构建 `bridge-remote`，校验 helper manifest 的 SHA-256 后上传固定名称 `bridge-remote-linux-x64`。跨平台 `client` job 依赖该 job；Windows runner 下载 helper 到 `.local/remote-helper/linux-x64`，调用 `scripts/package-rust-windows.ps1` 生成 `bridge-desktop-windows-x64.zip` 和 checksum sidecar，重新计算 ZIP 摘要，并执行 `scripts/test-rust-windows-preview-install.ps1` 的隔离安装、篡改拒绝、崩溃恢复、幂等与回滚测试。只有 Windows job 上传 `bridge-desktop-windows-x64` ZIP 与 `.sha256`；Linux 和 macOS 的既有编译、测试与 Linux 包流程保持不变。

Windows 的[本地打包命令](2026-12-21-windows-local-rust-package-entrypoint.md)和发行作业共用 Rust 脚本。各平台交付、组装与签名边界见[运行链切换](2026-12-30-rust-runtime-cutover.md)。

CI 使用 artifact 传递 helper，而不是从 Windows runner 重新交叉编译 Linux binary。helper manifest 仍由 Linux 打包脚本生成并在 Windows 包脚本中再次核对；安装测试只使用工作树 `.tmp` fixture，不访问真实安装目录、注册表、Codex 进程或用户会话。

## Alternatives considered

- **只在 Windows 执行 `cargo build`** — 构建速度快，但不能证明分发 ZIP、helper 完整性或事务安装行为，因此不足以支撑 Windows 预览替换。
- **在 Windows runner 交叉编译 Linux helper** — 可以减少 job，但会引入目标 linker/sysroot 和与已验收 Linux helper 不同的构建环境，不能复用现有 Linux x64 manifest 证据。
- **直接调用安装器覆盖 runner 的默认安装目录** — 能更接近真实桌面，却会污染 runner 状态；隔离安装脚本已覆盖相同的文件摘要、恢复和回滚边界，因此 CI 只运行 fixture。

## Consequences

- **收益**：每次 Windows Rust workflow 都产出带 checksum 的可下载 ZIP，并验证 helper、sidecar 清单和安装事务；Windows 预览发布入口不再只依赖人工本地构建证据。
- **代价与已知上限**：CI 不替换开发机已安装版本，不启动真实 Tauri UI 或连接 Codex/CC Switch/Magpie；真实 Windows GUI、provider 和用户会话验收仍需按 `docs/windows-rust.md` 单独执行。macOS 包和 Linux GUI 仍沿用各自现有 job。

## Verification

`remote-helper` job 的 manifest 校验与 artifact 上传、Windows job 的 package/checksum/隔离安装步骤均由 workflow 文件静态检查；本地不模拟 GitHub runner，也不运行真实安装替换。相关脚本在 Windows x64 runner 上分别负责 PE/ELF 架构、helper SHA-256、ZIP checksum 和事务恢复门禁。
