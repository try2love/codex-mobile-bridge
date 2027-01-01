# Agent Note: 桌面正式包验收、源码门禁与元数据工具的 Rust 化

Status: implemented

## Problem

正式桌面工作流 `.github/workflows/desktop.yml` 在构建和复用签名发行包时仍调用 Python 执行 Windows NSIS 安装载荷核验、macOS `.app`/DMG/ZIP 签名与组件身份核验、源码提交祖先与 Intel CI 基线比对，以及跨平台产物复用；同时 `scripts/build-desktop.py` 仍调用已移除的 `build-client-helpers.py` 与 `build-vnt.py`，导致正式打包前序步骤断链。若直接为消除 Python 而删除旧网关冻结脚本或把未签名 Rust/Tauri 候选归档改称为正式安装包，则会破坏尚未切换的 NSIS/DMG/Deb/AppImage 签名、升级 manifest 与回滚验证。

## Decision

`bridge-tools` 新增三个桌面打包与门禁二进制，在不改变正式包格式与未签名候选包隔离规则的前提下替代已具备等价能力的 Python 入口：

- `verify-windows-install` 替代并移除 `scripts/verify-windows-install.py`。它只接受唯一的 `dist/desktop/*-Windows-x64-Setup.exe` 与非空 `dist/desktop/win-unpacked`，拒绝已存在路径或重解析点目录，使用 Windows 原始命令尾参数传入未加引号的 `/D=<target>`（兼容含空格路径），限时 180 秒完成静默安装、60 秒轮询文件落盘，并逐文件比对 SHA-256。候选 `bridge-desktop-windows-x64.zip` 仍走独立的预览安装事务测试，不充当正式 NSIS 安装器。
- `verify-macos` 替代并移除 `scripts/verify-macos.py`。它解包或只读挂载 `.app`、DMG（强制校验 `/Applications` 符号链接并确保卸载）与 ZIP，校验 `update-version.json` 平台架构、`Info.plist` 产品标识、主程序与 `codex-mobile-gateway`、`cloudflared`、三个客户端 helper 的 `lipo` 架构及严格 `codesign`；对生产 `io.github.try2love.codexmobilebridge` 包强制要求 `CMBZCodePipeStarter.app` 绑定每个架构的网关 `CDHash`，并用内置更新公钥验证 `zcode-pipe-identity.json` 的 Ed25519 签名、产品版本及双组件 SHA-256/`CDHash`。打包运行时的四项 HTTPS 证书与主机名预检改由内置 `desktop_package::https` 驱动本地 Node TLS 服务完成，不再子进程调用 Python。
- `build-desktop` 提供 `write-update-version`、`prepare-native` 与 `verify-source <ancestor|exact|intel-reuse>`。它校验 `scripts/gateway-resources.json` 中每个相对路径非空且不越出仓库，生成声明 `bridge-data-v1` 的 `dist/update-version.json`，并接管 `desktop.yml` 中 `native-codex` 与 `package` 作业的 40 位小写提交 SHA、祖先关系和 Intel 基线 run `44759627600` 差异白名单校验；无参数直接调用时失败关闭，绝不把未签名 Rust 候选归档伪造为 `dist/gateway`。

`.github/workflows/desktop.yml` 的 `native-codex`、`package`、`linux` 与 `reuse` 作业同步改用 `bridge-tools` 下的 `build-desktop`、`build-client-helpers`、`prepare-upgrade-acceptance`、`check-artifact-privacy`、`verify-https`、`verify-macos`、`verify-windows-install` 和 `reuse-desktop-artifacts`，其中 `reuse` 作业移除 `actions/setup-python`。`scripts/build-desktop.py` 改由 Cargo 调用已迁移的 `build-client-helpers`、`build-vnt`、`bundle-cloudflared` 与 `bundle-conpty`，其余 PyInstaller 冻结步骤与 `tests/test_packaging_arguments.py` 保留至正式签名安装器与旧运行时整体退役。

关联历史决定见[原生辅助程序构建、VNT 快照与 DSH 插件的离线验收](2026-12-24-native-helper-and-plugin-tools.md)、[Rust 候选包更新元数据合同](2026-12-23-rust-candidate-update-metadata.md)、[正式桌面工作流中的 Rust Windows 验证作业](2026-12-23-rust-windows-formal-validation-job.md)、[正式桌面工作流中的 Rust macOS 编译矩阵](2026-12-23-rust-macos-formal-build-job.md)、[正式桌面工作流中的 Rust Linux 验证矩阵](2026-12-23-rust-linux-formal-validation-job.md)与[Rust/Tauri Python 运行时残留审计](2026-12-19-python-runtime-residual-audit.md)。

## Alternatives considered

直接删除 `scripts/build-desktop.py` 并让 `desktop.yml` 只保留 `rust-windows`、`rust-macos`、`rust-linux` 三个候选包作业，可以立即清空桌面构建中的 PyInstaller 调用；但未签名候选 ZIP/tar.gz 没有正式安装器、平台代码签名、`bridge-update.json` 签名资产及历史版本升级回滚承接，会把未签名候选冒充正式发布并破坏 `release.yml` 与既有 AST 布局测试，因此拒绝。

在 `verify-macos` 中继续通过 `Command::new("python")` 调用 `scripts/verify-https.py` 可以少写本地 TLS 探针驱动，但会让已迁移的 Rust 验证器继续隐藏活动 Python 子进程调用，在无 Python 环境及残留审计下失效，因此改用内置 Rust 协调器与仓库既有的 Node `node:https` 夹具服务直接完成四项 TLS 校验。

## Consequences

Windows NSIS 安装验收、macOS 发行包签名与组件证明验收、`desktop.yml` 的源码门禁、隐私扫描、HTTPS 预检及 `reuse` 作业不再依赖对应 Python 脚本，同时修复了 `build-client-helpers.py`、`build-vnt.py`、`bundle-cloudflared.py`、`bundle-conpty.py`、`check-artifact-privacy.py` 与 `verify-https.py` 移除后正式构建的衔接。工作区 `Cargo.lock` 已统一锁定，可在顶层以 `--locked --offline` 直接编排全部新二进制；`scripts/build-desktop.py`、`scripts/zcode_starter_bundle.py` 与 `tests/test_packaging_arguments.py` 仍随旧冻结网关保留，需待正式签名安装器切换后一并退役。

## Verification

由于并行改动期间顶层共享 `Cargo.lock` 由协调者统一维护，验证使用隔离包清单引用 `rust/tools/src/bin/{verify-windows-install,verify-macos,build-desktop}.rs` 执行离线 `cargo test --offline`（11 项单元测试全部通过）与 `cargo clippy --all-targets --offline -- -D warnings`（零警告）。测试覆盖空载荷拒绝、含空格安装路径 `/D=` 构造、文件缺失与篡改检测、唯一发行包筛选、Ed25519 组件身份验签与篡改拒绝、本地双端口 TLS 根证书信任与 `127.0.0.1` SAN 主机名拒绝、`bridge-data-v1` 版本元数据、超 32767 字节含中文路径 JSON 往返及 Intel CI 复用白名单。Node 侧 `windows-packaging-entrypoint`、`linux-packaging-entrypoint`、`rust-windows-product-metadata`、`rust-update-manifest`、`release-assets` 与 `desktop` 套件及隔离 Windows 预览安装事务脚本一并复验通过。本机为 Windows 环境，macOS `hdiutil`/`codesign`/`lipo` 真实系统命令执行仍需由 macOS runner 验收。
