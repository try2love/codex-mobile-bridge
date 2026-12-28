# Agent Note: Windows Rust 本地默认打包入口

Status: implemented

## Problem

Windows 桌面开发入口已使用 Rust/Tauri，但 `build:windows` 仍调用 Electron Builder。默认打包命令因此继续构建旧 Python/Electron 包；直接把正式 workflow 同时改用 Rust 预览 ZIP，又会越过现有签名安装器和升级验收契约。

## Decision

本地 Windows 默认打包命令 `build:windows` 委托给 `build:windows:rust`，后者调用 `scripts/package-rust-windows.ps1` 并生成 Rust/Tauri 预览 ZIP；本地构建前需导出匹配版本的 Linux x64 `bridge-remote` 与 manifest。`build:windows:legacy` 保留原 Electron Builder 命令；`.github/workflows/desktop.yml` 显式调用该 legacy 入口，因此现有正式 release 构建保持原样。Rust Windows workflow 仍独立产出 CI 预览 artifact，见 [Windows Rust artifact CI](2026-12-19-rust-windows-artifact-ci.md)。旧链在仓库全量退役前仍需保留，见 [Python 运行时残留审计](2026-12-19-python-runtime-residual-audit.md)。

## Alternatives considered

- **只保留 `build:windows:rust`，不改默认 `build:windows`** — 可避免改变已有脚本调用，但会让本地 Windows 默认打包继续落到 Electron/Python，和 Rust 桌面默认开发入口不一致，因此不采用。
- **同批把正式 workflow 也切到 Rust ZIP** — Rust 当前产物不是签名 NSIS 安装器，旧更新清单和升级验收仍要求原 Windows 安装包；先切会破坏现有 release 契约，因此不采用。

## Consequences

- **收益**：Windows 本地默认打包生成 Rust/Tauri 预览，同时旧正式 release 继续使用明确标名的 legacy 命令。
- **代价与已知上限**：本地预览和正式 release 暂时使用两套入口；Rust ZIP 不是正式发布或升级证明，macOS/Linux 旧打包链也仍未迁移。

## Verification

- `npm run test:windows-packaging-entrypoint` 检查默认/显式 Rust 别名、Electron legacy 命令及 `desktop.yml` 调用点；定向测试 2/2 通过。
- 最终本地 Windows x64 `npm run build:windows` 生成 Rust/Tauri 预览 ZIP，SHA-256 `196eb322014b1860d262a81809675dc6967169cf1ba35ca388f1dad46edab31e`；打包前需 `.local/remote-helper/linux-x64` 中同版本 helper 与 manifest。清单仅 6 个 Tauri、文档及 Linux SSH helper 文件，无本地 Gateway、Python、Electron、命名管道或 Unix socket payload。
- Windows 隔离安装事务测试覆盖安装、崩溃恢复、幂等与回滚，全部通过。最终原位安装事务 `.local/windows-preview/20261221-070638-265/record.json` 为 `installed`，EXE SHA-256 `55c6463001937e284757b69da761decb44f9f8f496fd79ecd56bbf0fbeb2d72b`。
- 只对路径与事务摘要匹配的旧 Bridge PID `53524` 请求主窗口正常关闭；新 PID `51216` 启动后，关闭其窗口确认进程退出，再启动 PID `14572` 留给用户观察。PID `14572` 主窗口可见、EXE 摘要匹配、没有 TCP listener，唯一直接子进程为 WebView2。
- `cargo test --locked --workspace --quiet` 全工作区 489 项通过、2 项忽略；Desktop/Storage 定向 125 项通过，Desktop/Storage Clippy、`cargo fmt --all -- --check`、12-package Rust boundary、`npm run test:desktop`（2530 通过、9 跳过）和 `npm run verify-notes`（598 篇）通过。
- 只读探针发现 Magpie 进程，`127.0.0.1:3425/v1/models` 返回 HTTP 200、13 个模型；未发现 CC Switch 进程。未读取凭据/profile、调用模型推理或修改配置；该 endpoint 探针不构成 Tauri 对 CC Switch/Magpie 的真实 owner/catalog 兼容验收。
- 移除首页 Gateway 提示后，`node --test tests/desktop.test.cjs` 120/120 通过；Windows `bridge-claude` 定向测试 31 项通过、1 项忽略。`npm run build:windows:rust` 生成 0.1.0 ZIP，SHA-256 `53773dafd059e1133ebdc8d19d4c9e670b049d0557a943ae8d78f2ce590ebfc7`，EXE `fd147bc60d7e4b4fd538331f65ea889b1c215a0548f5cf71a9206e0a37c74f62`，Linux remote helper `a6d943a210aa8c050d2d7e839ced70923013bd3486efc95be3aa9336549473d4`。Windows 稳定目录身份复用平台层句柄、卷序号和文件索引；路径比较接受长短路径别名并继续核验物理目录对象。最终安装事务 `.local/windows-preview/20261221-112827-861/record.json` 为 `installed`；只关闭路径和 EXE 哈希均匹配的 Bridge PID `19788`，没有终止 Codex App/Gateway。新安装 PID `26136` 运行且主窗口句柄可见，EXE 哈希与包一致，无 TCP listener。隔离安装/崩溃恢复/幂等/回滚测试及 601 篇 `npm run verify-notes` 均通过；`cargo fmt --all -- --check` 仍报告工作区其他既有格式差异，未批量格式化无关文件。计算机 UI 检查因本机 Codex app-server 退出而不可用，主窗口截图验收待人工观察。
- 首页 Gateway 服务说明移除后的重建包 SHA-256 为 `364a09f559b3cd156ee917ea31ffd8faf6ca618732d9a88e852afc12a383d0f7`，EXE SHA-256 为 `ff7efb7d580f43d382cd823535e4e949875948a21f85c7de642d62425af2e6eb`，事务 `.local/windows-preview/20261221-120215-918/record.json` 为 `installed`。隔离安装、崩溃恢复、幂等和回滚测试通过；本次在 Windows 上关闭已核验的 Bridge 窗口，未触碰 Codex 进程。新安装 PID `48980` 的 Tauri 主窗口可见，EXE 摘要匹配、TCP listener 为 0；完整前端测试为 2545 项通过、10 项跳过，Rust Claude/Desktop 测试 103 项通过、1 项忽略，Clippy、格式、12 包边界检查和 601 篇 Notes 校验通过。
