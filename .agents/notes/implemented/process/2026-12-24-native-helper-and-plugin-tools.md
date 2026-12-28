# Agent Note: 原生辅助程序、离线壳、依赖锁与验收脚本迁移至 Rust

Status: implemented

## Problem

`scripts/` 下剩余一批独立 Python 脚本，分别承担原生辅助程序编译（`build-client-helpers.py`）、VNT 构建与跨仓库快照核对（`build-vnt.py`、`sync-vnt.py`）、锁定外部组件打包与摘要门禁（`bundle-conpty.py`、`bundle-cloudflared.py`、`build_dependencies.py`、`native_build_paths.py`）、DSH 独立插件源码校验与无凭据导出（`check-dsh-plugin-source.py`、`package-dsh-plugin.py`）、移动端离线聊天壳生成（`build-offline-shell.py`）、打包运行时 HTTPS 证书预检（`verify-https.py`）、macOS ZCode 私有启动器绑定（`zcode_starter_bundle.py`）、原生历史只读探针（`prototypes/claude_history.py`、`prototypes/native_history.py`），以及主机级原生验收入口（`accept-windows-codex.py`、`verify-claude-archive.py`、`zcode-prototype.py`）。若不提供经过隔离测试验证的 Rust 等价实现，移除 Python 运行时后构建门禁、离线资源组装和只读协议探针都会断裂；而对仍有跨组 Python 导入者或尚未在目标平台完成原生链路的脚本贸然物理删除，又会破坏既有未迁移入口。

## Decision

在 `bridge-tools`（`rust/tools/src/bin/`）下按职责提供独立 Rust 二进制，不新增 Cargo 外部依赖，也不让任何业务 crate 依赖 `bridge-tools`：

1. **原生构建与 VNT 快照**
   - `build-client-helpers`：在 Windows 调用 `.NET Framework x64 csc.exe` 编译 3 个 C# 辅助程序并逐个执行 `--self-check`；在 macOS 按 `swiftc`、`strip -S -x`、ad-hoc `codesign` 与 10 秒限时 `--self-check` 顺序构建 4 个 Swift 辅助程序，任一步失败即中止，不控制真实客户端。
   - `build-vnt` 与 `native_build_paths`：保留 `CARGO_ENCODED_RUSTFLAGS` 对 `RUSTFLAGS` 的优先级及含空格路径的 `/bridge/{home,cargo,rustup,source,...}` 双分隔符重映射；锁定构建 `native/bridge-vnt`，打包二进制、两份许可证与排除任意层 `target` 的源码归档。
   - `sync-vnt`：`--check` 只读核对 `source.json` 规范文本与逐文件 SHA-256；同步模式仅在现有快照字节属于旧清单或当前源时原子替换，发现未登记改动立即拒绝覆盖。

2. **锁定外部依赖与 DSH 插件边界**
   - `build_dependencies`、`bundle-conpty`、`bundle-cloudflared`（共用 `locked_asset/mod.rs`）：只接受仓库锁文件中已审查的 SHA-256，绝不从下载字节学习期望摘要。`bundle-conpty` 校验 NuGet 命名空间元数据（ID、版本、`MIT` 许可）、唯一条目及 `MZ` 可执行头，提取 `conpty.dll` 与 `x86`/`x64`/`arm64` 三个 `OpenConsole.exe`；`bundle-cloudflared` 校验平台资产摘要，仅在 Linux 传输失败时回退同 tag 的 GitHub Contents API 并校验 base64 元数据。
   - `check-dsh-plugin-source`：通过 `git cat-file blob <commit>:<path>` 直接读取独立仓库固定 Git 对象（忽略上游工作区未提交改动），逐字节比对内置文件并校验 `manifestFields` 与 `manifestOverrides`。
   - `package-dsh-plugin`：严格按 8 项白名单生成 `<package>-<version>.zip` 与 `.tgz`，不遍历安装目录、不附带连接配置，目标文件已存在时拒绝覆盖并返回双包 SHA-256。

3. **离线网页壳、HTTPS 预检、ZCode 启动器与只读历史探针**
   - `build-offline-shell`：按 `web/assets.json` 与固定公开 URL 白名单拼接资源（拒绝未授权清单项扩展公开路由），递归计算被引用静态资源的 SHA-256 内容版本参数 `?v=<sha256>`，向唯一 `<html ` 根节点注入 `data-bridge-offline`，生成 `manifest.json` 并收集 `web/vendor` 许可证，直接供 `test-android-app-updates` 与 `test-android-cloud-home` 同目录调用。
   - `verify-https`：复用 `desktop_package/https.rs` 本地自签名/自定义 CA/主机名不匹配预检契约，支持 `--public-url` 注入本地回环端点完成无外网验证。
   - `zcode-starter-bundle`：提供 `prepare`、`verify`、`identity` 三子命令，校验网关包 `CFBundleIdentifier`、双架构 `lipo`/`codesign` `CDHash` 与 `CMBGatewayBrokerCDHashes` 绑定。
   - `claude-history` 与 `native-history`：分别保留 Claude JSONL 反向分块有界字节预算只读分页（文件变更或跨 scope 游标立即失效、剔除 sidechain）和 Codex 原生历史只读探测（拒绝 `thread/resume`、`turn/start`、完整历史加载与无界分页，强制 `.tmp` 隔离副本，脱敏设置值）。
   - `accept-windows-codex` 与 `verify-claude-archive`：移植一次性托管 Windows Runner 门禁、基线安装包签名/摘要校验、`config.toml` 用户配置保护、VT 屏幕擦除状态机及沙箱隔离预检（拒绝主目录可读或网络可达，Linux 缺 `bubblewrap` 绝不降级运行）。

4. **按实测与跨组引用边界删除 Python**
   - 已无活动 Python 导入方且在当前环境通过独立 Rust 测试的 10 个脚本（`build-client-helpers.py`、`build-vnt.py`、`sync-vnt.py`、`bundle-conpty.py`、`bundle-cloudflared.py`、`check-dsh-plugin-source.py`、`package-dsh-plugin.py`、`verify-https.py`、`prototypes/claude_history.py`、`prototypes/native_history.py`）及已被 Rust 单测完整替代的 6 个 Python 单测（`test_dsh_plugin_source.py`、`test_conpty_bundle.py`、`test_linux_build_download.py`、`test_native_history_prototype.py`、`test_build_dependencies.py`、`test_native_build_paths.py`）直接物理删除；`scripts/build-desktop.py` 与 `.github/workflows/desktop.yml` 中的对应调用点已切换至 `bridge-tools` 二进制。
   - 仍被移动端构建或 ZCode 归档测试直接导入/校验的 4 个已移植脚本（`build_dependencies.py`、`native_build_paths.py`、`build-offline-shell.py`、`zcode_starter_bundle.py`）暂留原文件，待对应移动端打包脚本与 macOS 原生签名验收切换后一并移除。
   - Linux 的 Claude 归档验收使用 `verify-claude-archive`。macOS 的沙箱与 PTY 需要单独验收，保留 `verify-claude-archive.py` 及其回归。`accept-windows-codex.py` 的托管 Runner 和 `zcode-prototype.py` 的旧会话管理器依赖分别跟随对应入口退役。

## 历史核对

检索 `proposed`、`implemented`、`rejected` 中相关脚本与模块决定：
- [VNT 云传输](../architecture/2026-12-02-vnt-cloud-transport.md)与[DSH 独立插件源码边界](../architecture/2026-10-29-dsh-plugin-source-boundary.md)：部分重叠，固定提交、快照摘要与无凭据包边界保持不变，执行入口迁至 `bridge-tools`。
- [Claude 本机归档能力凭据](../architecture/2026-12-09-claude-native-archive-capability.md)与[Rust Claude 已归档历史只读发现](../feature/2026-12-19-rust-claude-archived-history.md)区分验收和业务操作。Debian 在独立挂载点内运行 Claude Code 2.1.358，实际核对三个阶段的当前与全部项目。Rust 生成的八项回执由原消费者复核。运行时归档仍受独立的进程、文件与恢复检查约束。
- [ZCode 原生会话原型](../feature/2026-10-31-zcode-native-session-prototype.md)与[Rust/Tauri ZCode 官方远控迁移提案](../../proposed/architecture/2026-12-21-rust-tauri-zcode-official-remote.md)：`zcode-prototype.py` 依赖旧 Python `DesktopSessions` 与 CDP 注入原型，不在 Tauri 官方远控业务路径内，保留至旧 `bridge/clients/zcode/` 退役。
- [Rust 工具包与 Python 残留审计](../architecture/2026-12-24-rust-python-residual-audit.md)与[Rust Android 及 DSH URL 测试驱动迁移](../testing/2026-12-24-rust-android-and-dsh-url-test-drivers.md)：本篇补齐其引用的 `build-offline-shell` 及构建/验收工具二进制。无完全吸收或需转为 `rejected` 的历史笔记。

## Alternatives considered

### 为所有脚本保留 Python 薄包装或改扩展名隐藏源码

能免去调用方命令替换，但仍保留 Python 解释器依赖且违反迁移红线（禁止改扩展名藏源码或用空桩冒充等价），因此采用真实 `bridge-tools` Rust 二进制并如实保留尚未切断跨组导入的文件。

### 为 ZIP、tar、XML 与 HTTP 引入新的第三方 crate

可以减少对系统命令的调用，但需要改动共享 `Cargo.toml`/`Cargo.lock` 并扩大 `bridge-tools` 外部依赖白名单。复用现有工作区允许依赖与系统内置 `tar`、Windows PowerShell `System.IO.Compression`/`XmlDocument`、`curl` 即可在不触碰共享锁文件的前提下完成同等严格校验。

## Consequences

- `bridge-tools` 新增 16 个可独立离线编译与测试的二进制（`build-client-helpers`、`build-vnt`、`sync-vnt`、`check-dsh-plugin-source`、`package-dsh-plugin`、`bundle-conpty`、`bundle-cloudflared`、`build_dependencies`、`native_build_paths`、`verify-https`、`build-offline-shell`、`zcode-starter-bundle`、`claude-history`、`native-history`、`accept-windows-codex`、`verify-claude-archive`），未修改根 `Cargo.toml`、`rust/tools/Cargo.toml` 或 `Cargo.lock`。
- 构建机执行归档与下载工具时需具备系统 `tar`、`curl`（Linux 导出 ZIP 需 `zip`，Windows 解包 NuGet 需系统 `powershell.exe`）。
- 跨组调用方（`.github/workflows/*.yml`、`scripts/build-desktop.py`、`scripts/build-mobile-*.py`、`scripts/prepare-harmony.py`、`scripts/ci-android-build.sh`、`scripts/sign-zcode-launcher.cjs`、`rust/tools/src/bin/verify-macos.rs`、`tests/test_resource_layout.py` 等）需在统一收口时切换到 `cargo run --locked -p bridge-tools --bin <name> -- ...`。
- 验证证据（Windows 工作树 `refactor/rust-tauri` 分支，全部隔离在 `.tmp` 夹具内，未联网、未读真实凭据、未控真实客户端）：
  - `cargo test --locked --offline -p bridge-tools` 指定上述全部 16 个 `--bin` 共 38 项单元测试全部通过（含 Windows 3 个 C# helper 真实编译与 `--self-check`、真实 `web/` 目录离线壳构建与版本哈希重写、本地 Node TLS 服务器正反例握手校验、Git 树对象漂移检测、ConPTY NuGet XML/MZ 校验、Claude/Codex 历史只读预算与游标失效门禁）。
  - `node scripts/check-rust-boundaries.cjs` 通过（`bridge-tools` 保持无本地依赖叶节点）。
