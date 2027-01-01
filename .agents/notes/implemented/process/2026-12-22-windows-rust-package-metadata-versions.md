# Agent Note: Windows Rust 候选产品元数据与 helper 版本分离

Status: implemented

## Problem

Windows Rust 预览清单 v5 只记录一个 `version`，打包器将 Cargo workspace 版本同时当作桌面产品版本与远端 helper 版本。更换 Tauri 产品身份时，这种耦合会让 helper 版本被产品发布号覆盖；若安装器拒绝旧清单或事务记录，仍待恢复的预览安装也会无法回滚。

## Decision

Tauri 构建脚本按 Cargo 的 `OUT_DIR` 生成原版页面和适配器。编译宏通过合并后的 `TAURI_CONFIG` 读取本次构建的绝对资源目录，版本号和产品标识仍来自调用者的打包配置。不同目标目录的 Cargo 锁彼此独立。若调试检查和发行构建共用源码树中的暂存目录，一方清理时另一方可能正在内嵌样式表。清理限于当前输出目录，打包验收从 Tauri 实际资源表读取页面和脚本。参见[运行时纯度检查](../simplification/2026-12-20-rust-runtime-purity-guard.md)。

Windows 候选打包从根 `package.json` 读取产品 `version` 与 `build.appId`，并仅在执行 `cargo build` 的子进程环境中用 `TAURI_CONFIG` 覆盖 Tauri `version`/`identifier`。脚本保存并恢复父进程原有 `TAURI_CONFIG`（未设置时在构建后移除）。Cargo workspace `version` 保持 crate 版本，并继续与 Linux x64 helper sidecar 的 `version` 核对。

`rust/desktop/build.rs` 同样从根 `package.json` 读取产品版本并导出编译期 `BRIDGE_PRODUCT_VERSION`；桌面 `update.current` 快照使用该产品版本，而不把 `CARGO_PKG_VERSION` 当作桌面发行版版本。Cargo crate 与远端 helper 版本仍保持独立。该产品版本快照在所有桌面构建中使用统一 package metadata 来源，不意味着正式应用内更新已实现。

Windows 预览包清单使用 format v8，字段 `version` 表示产品版本、`identifier` 表示 Tauri 产品身份、`helperVersion` 表示 helper/Cargo 版本。安装器按 format 解析：v5 保留原精确字段集，并把其 `version` 视作 helper 版本；v6 至 v8 提供独立的 `helperVersion`，并以其校验 helper sidecar。v5/v6 固定六项载荷，v7 增加 Hosted 的两项组件，v8 再增加 VNT 可执行文件、摘要、两份许可和源码归档，共十三项。每种格式各自核对精确文件与目录集合，不能通过增加可选文件模糊旧格式。

v8 的 VNT 文件同时接受逐文件摘要、独立 checksum sidecar、PE x64 与非空许可源码核验；恢复和回滚重验同一组件。安装包与预览替换共用当前载荷边界，具体桌面生命周期见[桌面网关与原生会话](../../proposed/architecture/2027-01-01-rust-desktop-gateway.md)。

新安装事务使用 format v2，分别保存 `productVersion` 和 `helperVersion`。v5 manifest 没有独立产品版本，因此从 v5 安装时 v2 的 `productVersion` 与 `helperVersion` 都记录唯一的旧 `version` 值；它不证明旧 EXE 的产品版本。format v1 历史记录继续保留原字段 `previewVersion`，读取时只把它用于旧 helper 版本校验，不改写成新 schema。恢复、回滚和崩溃恢复均使用事务格式对应的 helper 版本；包 manifest 不复制进安装目录。该候选格式不替代正式签名安装器、更新清单或旧 release workflow。

这部分完成[正式产品身份与资料迁移提案](../../proposed/architecture/2026-12-22-rust-tauri-product-identity-profile-transition.md)中的 Windows 候选元数据与桌面产品版本快照接线；正式 release、签名更新链和 macOS/Linux Tauri identity/package 入口仍由该提案约束。

## Existing decisions reviewed

- [手动 Windows Rust 预览 artifact 工作流](2026-12-22-windows-rust-preview-artifact-workflow.md)：沿用隔离候选 artifact，不改正式发布流程。
- [Windows Rust 预览事务恢复](2026-12-18-windows-preview-transaction-recovery.md)：沿用逐文件摘要、失败关闭与历史事务恢复，扩展版本化记录字段。
- [正式产品身份与资料迁移提案](../../proposed/architecture/2026-12-22-rust-tauri-product-identity-profile-transition.md)：本决定仅落地 Windows 候选身份/版本与安装事务子范围，不改变固定 Rust profile namespace。

## Alternatives considered

- **把 Cargo workspace/crate 版本整体改为桌面产品版本** — 可让 Tauri 默认版本表面一致，但会把 CLI、remote helper 与各 Rust crate 版本绑定到桌面发行节奏，因此保留独立版本域。
- **拒绝所有历史 v5 manifest/v1 transaction** — 简化解析器，但会阻断既有预览安装记录的恢复与回滚，因此保留严格的旧格式分支。
- **在 transaction v1 上直接新增可选 helper 字段** — 可少一个版本分支，但会改变 v1 的字段含义并令历史记录与新记录不易区分，因此新 writer 使用 v2、旧 v1 保持原样。

## Consequences

- **收益**：候选 Tauri 产品身份、桌面产品版本快照与 helper 版本分别有明确来源；历史 v5/v1 记录仍可按旧语义核验和回滚。
- **代价与已知上限**：安装器维护 v5 至 v8 的精确 package manifest 和两代 transaction schema；历史 v5 不包含独立产品身份/版本，无法从旧格式还原这类元数据。候选 ZIP 没有签名，不能接入正式更新器或正式发布。

Windows 上 Tauri 优先尝试把 frontendDist 解析成 URL，普通盘符也能被当作协议名。生成目录使用 canonicalize 返回的扩展长度绝对路径，避免编译成功后启动时找不到内嵌页面。桌面测试从实际资源表核对原版页面和适配器，打包测试再通过 WebView2 控件核对窗口。

## Verification

当前 v8 十三项载荷通过隔离预览安装、崩溃恢复、重复拒绝和回滚；v5/v6/v7 的合成历史包分别通过旧格式安装与回滚。VNT checksum sidecar 与主清单一致但与映像不一致时，目标哨兵文件保持原样，安装拒绝。产品元数据与 Hosted 打包合同共 7 项通过。此项不等于正式 NSIS 安装或已安装应用更新。

脚本合同 `node --test tests/rust-windows-product-metadata.test.cjs` 为 5/5 通过；和 Windows 默认入口测试联合运行时为 7/7。PowerShell AST 解析通过；`powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/test-rust-windows-preview-install.ps1` 通过合成 v5/v6 包、v1/v2 事务、恢复、回滚与崩溃点测试。

桌面产品版本快照由 `cargo test --locked --offline -p bridge-desktop` 覆盖：94 项通过，测试将 `package.json.version`、编译期 `BRIDGE_PRODUCT_VERSION` 和 `update.current` 三者逐项对齐。联合 `node --test tests/rust-windows-product-metadata.test.cjs tests/desktop.test.cjs` 为 125 项通过；`cargo fmt --all -- --check`、bridge-desktop strict Clippy、`git diff --check` 与 `npm run verify-notes`（633 篇）通过。

Windows x64 候选包以 `package.json` 产品版本 `2.2.3`、Tauri identifier `io.github.try2love.codexmobilebridge` 和 helper 版本 `0.1.0` 原位安装；ZIP SHA-256 为 `655d820492c572e37cbf906e77cd1ff1205bb155da285f9da2d4d68e31d1f50c`。事务 `.local/windows-preview/20261222-072518-298/record.json` 状态为 `installed`，分别记录产品与 helper 版本；安装 EXE SHA-256 `78f1c87d5243b9de3bf678ea78ebd42a7b0f35a5327b5e71e44ab9c2b84f1742` 与包 manifest 一致。安装后 Bridge PID `20828`、窗口标题 `Codex Mobile Bridge`、句柄非零、`Responding=True`，该进程拥有的 TCP listener 为 0。包只含 Tauri EXE、许可/说明文件与 Linux x64 Rust helper，不含 Python/Electron 运行时载荷；未访问真实 profile、账号、凭据、Codex 会话或 provider 服务，也未发布 artifact。原生应用视觉读取因本机 Codex app-server 退出而未能完成；因此不能把窗口响应或源码回归当作截图级 UI 验收。
