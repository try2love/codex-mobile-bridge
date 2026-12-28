# Agent Note: Windows Tauri 本机客户端安装清单

Status: implemented

## Problem

Rust/Tauri 桌面通过 `desktopSessions({action:"clients"})` 返回空清单，并隐藏旧客户端管理页。迁移 Windows 本机客户端功能时，需要先提供不依赖账号、会话或 Gateway 的安装发现结果；若复用旧 `DesktopSessions.scan()` 或 `clients()`，会把设置写入、进程状态和账号就绪检查一起带入，并扩大只读命令的权限。

## Decision

新增独立无参数只读 `client_install_snapshot` Tauri command，返回 typed `ClientInstallSnapshot`。Windows 仅发现常见路径下 Codex、Claude Desktop、DeepSeek Harness 和 ZCode 的可执行文件；每项只投影 provider id、展示名、是否发现及已发现可执行路径。`available` 表示该平台提供此扫描，不表示扫描覆盖了所有安装渠道。没有发现时仍为可用的空清单。macOS/Linux 返回 `available:false` 和空数组，不调用扫描器。

Windows 扫描器以显式的根目录结构运行；生产 command 只从 `LOCALAPPDATA`、`ProgramFiles` 与 `ProgramFiles(x86)` 环境变量构造根目录，测试只将 synthetic/temp roots 显式传入纯扫描函数，不调用生产默认入口或读取测试机环境变量。扫描器检查固定的常见相对路径、固定可执行文件名及 Claude 的单层 `app-*` 目录。ZCode 仅检查 `ZCode/ZCode.exe`、`ZCode Desktop/ZCode.exe` 与 `Z.ai/ZCode/ZCode.exe`。候选必须是常规文件，逐组件拒绝符号链接或 Windows reparse point，且规范路径仍在受限安装根内；同一规范路径去重。除此以外，Tauri 的 ZCode client row 还可以从已有受信 `legacy_data_dir` 中只读解析 `desktop-sessions/settings.json` 的 ZCode application 字段，再校验父目录身份、本机绝对 `ZCode.exe`、reparse components 与 `resources/app.asar`。该登记路径只控制已安装行显示；不返回路径、不启动、不连接、不读取 ZCode 账号/会话，也不写入设置。

UI 不另造安装清单组件，而是将已安装的 Codex/Claude/DeepSeek/ZCode 以只读、未启用、不可选择的 client row 投影到原版“客户端与接入”表格。ZCode 原管理入口可打开原版官方远控面板；Codex 行只显示本机只读状态；不可用行使用通用状态文案，不以 Rust/Tauri 版本或“未迁移”解释内部实现。未迁移操作 fail closed。单独的 `client_install_snapshot` command 仍能给本机 renderer 返回 typed manifest；原版列表行不暴露可执行路径。没有安装时对应行隐藏。该 UI 投影不恢复 Gateway 扫描器、账号检查、客户端启停、添加/删除配置、进程探测、会话或连接能力。当前 Gateway 服务限制保持不变。

## Alternatives considered

复用旧 `desktopSessions({action:"clients"})` 可少建一条 action，但该响应混合账号/运行状态，旧扫描还会更新缓存和适配器设置，违反只读边界，因此不采用。

枚举 Windows 注册表或 WindowsApps package registration 能发现更多商店安装，但本切片把范围限于常见文件系统路径，不读取注册表或 WindowsApps；受保护目录与包身份还需要独立验证，因此本切片不做。

## Tests and evidence

- Windows 当前 `cargo test --locked --offline -p bridge-platform client_install`：5 项合成安装路径扫描测试通过，覆盖 Claude 单层版本目录、Codex/DeepSeek/ZCode 常见路径、错误文件名、非本机路径、去重和 reparse 拒绝，没有扫描真实安装根。`bridge-desktop zcode_mid::tests` 7 项通过，覆盖受信旧设置登记路径验证；`desktop_client_inventory_exposes_only_registered_zcode_install_presence` 通过；desktop 全部 106 项通过。
- Windows MSVC `cargo check --locked --offline --tests -p bridge-platform -p bridge-desktop --target x86_64-pc-windows-msvc` 通过；bridge-platform/client-install 与 bridge-desktop 106 项 Rust 测试、strict Clippy 和工作区格式检查通过。
- `node --test tests/desktop.test.cjs tests/rust-tauri-original-ui.test.cjs tests/rust-tauri-zcode-original-ui-bridge.test.cjs`：124 项通过，覆盖原版 client row 只读安装投影及旧管理页复用。
- 当前 Tauri 安装版中性客户端状态文案由 `client_inventory_snapshot()` 投影；`node --test tests/rust-tauri-original-ui.test.cjs` 10 项通过，明确禁止原版 client row 出现 Rust/Tauri 迁移说明。实机客户端页保留原表格和操作列；禁用动作使用通用不可用状态。Windows `desktop_client_inventory_exposes_only_registered_zcode_install_presence` 还逐项断言所有公开 client `description`/`reason` 都不包含 Rust、Tauri 或“尚未迁移”，并继续确认不泄露安装路径。
- 当前主机只读核验未发现常见 ZCode install path 中的文件、运行中的 ZCode.exe 或旧 Bridge userData pointer，因此这次不能证明真实 ZCode 安装行在此机器显示；合成路径回归验证覆盖该逻辑。
- `npm run verify-notes`：627 篇笔记树/格式及归档校验通过。当前主机只读核验未发现常见 ZCode install path 中的文件、运行中的 ZCode.exe 或旧 Bridge userData pointer；因无可读取的既有登记，不能证明真实 ZCode 安装行在此机显示。未读取账号/凭据/会话、启动/连接客户端或触达用户会话。

## Consequences

常见路径扫描会漏掉 MSIX/Windows Store、可移植版、改名目录和用户自定义安装；`available:true` 仅说明扫描执行成功，UI 必须把结果描述为“常见位置发现”而非完整安装清单。完整路径可能包含本机用户名，因此只在本地 Tauri 页面使用，不持久化或传输。旧 Electron 发现与配置能力继续保留作行为参考，不作为 Rust fallback。

该切片恢复了桌面端安装候选的基本可见性，同时保持命令窄化为 main window 专属无参数查询；代价是不显示完整安装目录清单、不提供客户端启停或账号状态，也不覆盖非 Windows 平台。路径候选不是签名/产品身份验证，不得作为启停、账号/会话路由、凭据读取或自动连接授权。

## 既有笔记审计

- [Tauri 桌面仅作本机命令宿主](../../implemented/architecture/2026-12-20-rust-desktop-command-host.md)：部分重叠，继续约束本机命令与 Gateway 分离；本提案新增纯安装清单能力，不恢复服务端入口。
- [客户端来源与能力边界](../../implemented/architecture/2026-12-09-client-provenance-and-capabilities.md)：部分重叠，客户端来源与原生能力仍须区分；本提案不把发现结果提升为可运行/可连接能力。
- [独立客户端实例](../../implemented/architecture/2026-11-05-independent-client-instances.md)：部分重叠，安装元数据不创建独立实例或修改默认配置。
- [复用安装清单并补齐 Antigravity 发现](../../implemented/bug-fix/2026-11-10-client-inventory-and-agy-discovery.md)：部分重叠，借鉴非秘密安装输入与发现/运行状态分离；其 Python Gateway 缓存、进程核验和 Antigravity 行为不纳入本切片。
