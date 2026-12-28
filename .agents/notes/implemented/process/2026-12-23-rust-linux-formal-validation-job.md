# Agent Note: 正式桌面工作流中的 Rust Linux 验证矩阵

Status: implemented

## Problem

正式 `desktop.yml` 的 Linux job 仍构建 Electron/Python Gateway，Linux Rust 包只在独立 `rust-client.yml` 中验证；因此一次正式桌面工作流不能同时给出 Rust Linux 桌面包、原版前端回归和无 Python 运行时证据。

## Decision

新增 `rust-linux` 矩阵，分别在 Ubuntu x64 与 ARM64 runner 上执行 Rust boundary check、格式检查、workspace Clippy、workspace 测试、原版桌面前端回归、`scripts/cargo-linux.sh package-linux desktop` 和 `package-linux cli`。两个包都用 sidecar SHA-256 校验；CLI 额外在无图形环境执行 `--version`，x64 桌面额外运行 `smoke-rust-linux.sh`，确认 Tauri 桌面不启动 Gateway listener。该 job 不安装 Python、Electron、PyInstaller，也不消费旧 Gateway。

现有 `linux` job 暂不删除，因为它仍承载尚未迁移的 Electron/Python 正式包、Deb/AppImage 发布契约和历史 smoke。Rust artifact 使用独立的 `desktop-Linux-<arch>-rust` 名称，避免把候选包误当作旧发布包。

## Verification

Linux 与 macOS 桌面打包器共用 `scripts/package-rust-product.sh`，按根产品版本和标识覆盖 Tauri 配置。Windows 从同一个产品文件取值。三个打包器均在暂存时运行桌面 `--version`，要求实际 Tauri Context、构建期产品元数据与本次打包输入匹配。该路径在创建资料、窗口和网络服务之前返回。仅检查清单会放过旧程序与新清单混装。CLI 和远端助手使用独立版本。详见[产品身份](../../proposed/architecture/2026-12-22-rust-tauri-product-identity-profile-transition.md)。

Debian x64 的打包夹具覆盖两种架构和身份错配，真实 x64 归档通过摘要、无显示器身份回读和隔离 Xvfb 下两次启停。两次均未监听端口或产生网关日志。macOS 只运行了模拟打包工具链。

本地使用 `js-yaml` 解析 `.github/workflows/desktop.yml`；`node --test tests/windows-packaging-entrypoint.test.cjs` 通过 4 项；`git diff --check` 通过。WSL Debian 的 Linux ext4 build copy 实际生成并校验 `bridge-desktop-linux-x64.tar.gz` 与 `bridge-cli-linux-x64.tar.gz`，CLI `--version` 输出 `0.1.1`，桌面包清单不含 Gateway/Python/Electron；该 WSL 镜像没有 `xvfb-run`，因此桌面 smoke 只由 hosted Linux job 执行。GitHub hosted runner 尚未执行，Linux x64/ARM64 原生 CI 结果不能由本地 Windows 环境代替。

## Alternatives considered

直接把现有 `linux` job 改为 Rust 会立即移除 Electron/Python 正式包和尚未迁移的 Debian/AppImage/updater 合同；只继续依赖 `rust-client.yml` 则无法在正式桌面 workflow 中留下同次源码的 Linux 桌面证据，因此先增加隔离矩阵。

## Consequences

正式工作流现在会产出可审计的 Linux Rust 桌面 artifact，并为后续退役旧 Linux 打包链提供持续检查；代价是普通构建暂时并行执行旧链和新链，直到签名、安装器、更新器及真实平台验收完成。
本地 `build:linux` 入口已指向 Rust（显式别名 `build:linux:rust`）；旧 Electron/Python 打包仅保留为 `build:linux:legacy`，正式旧 job 会显式调用它，避免默认开发入口继续拉起旧运行链。
