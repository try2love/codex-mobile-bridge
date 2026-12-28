# Agent Note: 正式桌面工作流中的 Rust macOS 编译矩阵

Status: implemented

## Problem

Rust/Tauri macOS 只在独立客户端 workflow 中做 workspace 编译，正式 `desktop.yml` 仍只有 Electron/Python 打包路径。没有同一工作流的 macOS Rust 编译结果，三平台迁移证据不连续。

## Decision

新增 `rust-macos` 矩阵，在 macOS ARM64 与 Intel runner 上执行 Rust boundary check、格式、workspace Clippy、workspace 测试、原版桌面前端回归，并通过 `scripts/package-rust-macos.sh` 组装带 `Info.plist` 的未签名 `.app` ZIP 与 SHA-256 sidecar，上传独立的 `bridge-desktop-macos-<arch>-rust-build` artifact。该 job 不安装 Python、Electron 或 PyInstaller，也不把候选包当作签名 DMG 或正式更新包。

现有 `package` job 的 Electron/Python macOS DMG/ZIP、签名和升级契约保持不变；正式 Rust macOS bundle、签名、安装器与原生 UI 验收仍是后续切片。

## Verification

`bash -n scripts/package-rust-macos.sh`、`js-yaml` 解析 `.github/workflows/desktop.yml` 成功；`node --test tests/windows-packaging-entrypoint.test.cjs` 通过 6 项；`git diff --check` 通过。Hosted macOS runner 尚未执行，不能把本地 Windows 或 Linux 构建结果当作 macOS 原生验收。

## Alternatives considered

立即把 macOS `package` job 改成 Rust 裸 binary 会移除现有 DMG/ZIP、签名和 updater 输入；只依赖独立 Rust workflow 又无法在正式桌面 workflow 留下同次源码的 macOS 结果，因此先增加隔离编译矩阵。

## Consequences

正式工作流现在能并行发现 macOS Rust 编译、边界或前端回归问题，并为后续 `.app` 打包迁移提供基础；代价是旧 macOS 发布链暂时继续存在。
构建入口和候选边界另见[macOS Rust/Tauri 候选说明](../../../../docs/macos-rust.md)。
本地 `build:mac` 入口已指向 `build:mac:rust`；旧 Electron/Python DMG/ZIP 仅保留为 `build:mac:legacy`，正式旧 job 会显式调用它。
