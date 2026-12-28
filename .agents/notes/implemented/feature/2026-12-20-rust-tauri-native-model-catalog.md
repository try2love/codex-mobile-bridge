# Agent Note: Tauri 桌面直读 Codex 原生模型目录

Status: implemented

## Problem

Windows Tauri 已移除 Bridge Gateway，因此原先依赖 `/api/sessions/{id}/catalog` 的模型目录按钮在桌面没有可用入口。`bridge-codex` 已有 CC Switch、Magpie 和 OpenAI-compatible profile 的只读目录读取器，但此前只能由 Gateway crate 或合成测试调用，无法证明桌面命令宿主能够直读当前 Codex 原生配置。

## Decision

Tauri 增加 `codexCatalog` 本机命令。命令只连接已经存在且通过 owner/数据目录核验的 Codex app-server，读取索引中最近的非归档会话以保留其 cwd/provider，再调用现有 Rust `Codex` 模型目录读取器。它只执行 `config/read`、必要的认证环境核验和 `model/list`，不启动 daemon、不恢复或切换会话、不写入配置、不回退 Python、Electron 或 Bridge HTTP。

账号页的只读模型详情另调用 `Codex::account_model_catalog`，以 `config/read` 的活动默认 profile（`includeLayers:false`，不附加 `cwd`）作为账号作用域，不依赖 SQLite 会话索引或最近会话项目目录。这样刚切换 Magpie/CC Switch profile 或尚无会话时，账号卡读取的是当前身份模型目录。此入口仍连接既有原生 app-server、核验活动账号快照和 owner；远程 URL、header、凭据和路径都不由 renderer 提交。会话内模型目录继续使用该会话登记的 cwd/provider，两个请求作用域不能互相借用。

桌面页面通过 `window.bridgeDesktop.codexCatalog()` 显式触发读取，概览成功后只展示来源、模型 ID 与名称；失败显示明确错误，不伪造空目录。命令不接受浏览器指定的 cwd、provider、凭据或任意路径。

## Alternatives considered

继续从桌面访问 Gateway HTTP 会重新引入已移除的桌面服务和端口生命周期，不采用。直接解析 `config.toml` 无法证明原生 app-server 的有效 profile、cwd 合并和 owner 身份，不采用。让命令启动或恢复一个会话可以覆盖无活动索引的情况，但违反被动读取和不激活会话边界，不采用。

## Consequences

Windows Tauri 现在有一条不依赖 Gateway 的本机模型目录读取路径，可覆盖已存在 Codex 会话使用的 CC Switch、Magpie 或其他原生 provider。没有可核验的 Codex app-server、没有索引会话或目录读取失败时，桌面不会回退其他来源。该切片仍不迁移账号切换、模型写入、会话发送或 SSH/WSL 目录；真实 CC Switch 安装和 macOS 原生验收仍需单独验证。

## Testing

Rust 单元测试覆盖命令输入边界、无 Gateway 桌面模式和 CC Switch/Magpie 原生目录合成契约；Tauri adapter 测试确认命令直接通过 `core.invoke` 调用。`tests/rust-tauri-model-catalog-ui.test.cjs` 使用假 DTO 验证显式读取后可展示 CC Switch/Magpie 来源及 Unicode 模型路由，并确认 endpoint/header/API key canary 不进入页面文本；该合成 UI 合同不证明真实 Codex owner 或 provider 联调。`cargo test --locked -p bridge-desktop` 通过 15 项，`cargo test --locked -p bridge-codex` 通过 116 项、忽略 2 项；边界检查、格式检查和 Notes 校验通过。Windows v4 包构建、隔离安装/回滚和原位替换均通过，当前安装版显式按钮可见；点击时因本机 Codex socket 未监听而返回 owner 核验错误，未启动 daemon、Gateway 或任何回退服务。Magpie 本地进程/API 仍可独立运行，但没有 Codex owner 时不把它伪装成 Tauri 原生目录成功。

后续 Windows x64 现场复核已由 AF_UNIX socket owner path fix 解锁：当前运行 Rust Codex owner verified，生产 `Codex::latest_model_catalog()` 只读 SQLite，使用原生 `config/read`/`model/list` 返回 Magpie source、28 个模型且无 catalog error。独立 owner snapshot 前后相同，未读凭据/输出模型名称/写入配置。repo ignored live smoke 脱敏结果为 `activeCcSwitchProfile=false`、`magpieManaged=true`、`modelCount=28`、`ownerVerified=true`；没有活动 CC Switch profile 供现场验收，Tauri WebView 点击链也未自动化。详见 [Windows CC Switch/Magpie 只读复核](../process/2026-12-22-windows-cc-switch-magpie-readonly-check.md)。

2026-12-22 追加现有桌面账号页的兼容接线：其既有 `accounts({entry:'desktop',action:'details',id,section:'models',refresh?})` 请求仅允许 79 位 Rust 活动身份摘要 ID，并由账号作用域读取器核验后将类型化模型 DTO 投影回原 `details.models` 行。Linux Gateway 与 Tauri 桌面共用此详情投影；Rust `ModelCatalog` 本身没有 HTTP `status` 字段，因而无 `modelError` 的未包装 typed DTO 投影为 ready，显式 blocked/error 快照保持 error。页面沿用既有账户行和模型按钮，不新增 HTML/CSS 或迁移文案，不查询旧归档账号，也不写账号凭据。账号作用域显式验证无会话时仍按 `config/read` 当前活动 profile 查询；session-scoped 模型读仍用 session cwd/provider。Windows CC Switch/Magpie 与账号页原生 provider 仍以相应实机结果为准，合成回归不能替代 CC Switch/Magpie Tauri UI 实机验收。

2026-12-23 账号目录回归覆盖 Rust DTO 不带 HTTP 状态字段、活动配置无项目 cwd、配置在请求期间变化、可选原生 provider 字段为 `null`、API 模型 GET 和环境认证缺失失败关闭。隔离 Linux Codex fixture 已验证真实 Rust Gateway 不启动第二个 runtime 即返回活动模型投影；空索引 fixture 返回两个上游模型，`env_key` owner 环境不可验证 fixture 返回模型错误且不发起上游模型 GET。Windows 本机 Tauri WebView 接线和 CC Switch app-server profile 需要继续实测。
