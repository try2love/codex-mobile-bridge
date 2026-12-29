# Agent Note: Rust/Tauri Python 运行时残留审计

Status: implemented

## Problem

Direct Codex 连接旧逻辑已经在 Python Gateway 中失败关闭，但仓库仍同时保留旧 Electron/Python 桌面链和新的 Rust/Tauri 链。若不区分两条入口，后续迁移很容易把旧 `desktop.py`、PyInstaller Gateway 或 Windows local-service holder 误判成 Rust 的依赖，或者在 Rust 代码中重新加入 Python fallback，令“新客户端不依赖 Python”无法持续验证。

## Decision

Windows x64 已把[Claude Desktop 文件连接和原生会话控制](../feature/2026-12-29-windows-claude-desktop-control.md)接入 Tauri。原版开关、初始化、直接和暂存回执、会话列表、历史、项目首条消息、改名、压缩、文本发送、审批、停止及可核验 API 接入的模型设置由 Rust 处理。Code 的按消息分支与可逆归档通过 Windows 签名连接器夹具。真实原应用、官方登录下的模型写入与桌面附件仍需专项验收。Linux 服务没有获得这条本机桌面权限。

Linux 网关的[公共重置动态](../feature/2026-12-29-rust-account-reset-outlook.md)沿用原版设置、账号卡片和第三方通知。预测与公告按各自来源开启，个人额度与会话控制另行核验。

Rust/Tauri 生产入口的当前运行时路径为：`bridge-desktop` 是 Tauri 本机命令宿主，不链接或启动 Gateway、不绑定 HTTP，也不创建 Bridge 管理 IPC；只有 Linux `bridge-cli` 以独立服务模式持有 Gateway。Codex 身份读取由 Rust `bridge-codex` 连接既有 app-server control socket；该原生端点不属于 Bridge 管理 IPC。Rust 工作区与 Tauri adapter 不导入 Python 模块，不执行 `desktop.py`，不读取 `CMB_PYTHON`，也不加载 PyInstaller 目录。

扫描结果按迁移风险分级：

- **Rust 生产入口**。Windows 的 `start.cmd`、macOS 的启动脚本及 `npm run desktop` 打开 Tauri。三个平台默认打包、解包和生命周期验收走 Rust。Linux 的 `start-linux.sh --cli` 与 `build:cli:linux` 提供独立网关。服务、桌面与 SSH 助手都直接使用 Rust 客户端适配器。桌面不打包 `dist/gateway`。
- **Electron 运行入口**。`desktop:legacy` 仍经 `desktop/shared/controller.cjs` 在开发时调用 `desktop.py`，在安装包里调用冻结的 Gateway。Windows 本机服务和旧 ZCode 控制器仍依赖该进程。Tauri 已有[独立登录](../architecture/2026-12-22-rust-tauri-zcode-incognito-login-window.md)和 [Relay 浏览](../architecture/2026-12-22-rust-tauri-zcode-explicit-connect.md)，真实官方账号和其他平台仍需验收。
- **正式打包**。`desktop.yml` 的旧作业显式调用 `build:windows:legacy`、`build:mac:legacy`、`build:linux:legacy` 和 `scripts/build-desktop.py`。PyInstaller 目录及登录启动配置归这些旧包。Windows [隔离升级验收](2026-12-23-rust-windows-formal-validation-job.md)及[独立签名清单](../architecture/2026-12-25-rust-tauri-signed-downloads.md)验证候选产物。正式签名和既有用户升级继续受[产品身份](../../proposed/architecture/2026-12-22-rust-tauri-product-identity-profile-transition.md)约束。
- **业务运行路径**。旧版 Hosted Desktop、远端终端、部分账号和平台操作仍依赖 Python。Windows 的[停止态 Codex 接入](../feature/2026-12-28-windows-codex-native-selection.md)、[同路由 API 切换](../feature/2026-12-28-windows-codex-live-api.md)和[Harness 官方 Web](../feature/2026-12-28-tauri-harness-web.md)由 Rust 本机命令处理。Linux CLI 的[手机端官方 Web](../feature/2026-12-28-rust-cli-harness-web.md)已用两种浏览器验证，真机待验收。Rust 的[本机 Claude 工作台](../feature/2026-12-28-rust-linux-claude-session-control.md)与[桌面新建](../feature/2026-12-21-rust-tauri-claude-session-create.md)共用原生握手及首条消息确认。Windows Tauri 使用[独立控制模式](../feature/2026-12-28-tauri-claude-remote-control.md)在 WSL 和受管 SSH 上显式继续和新建 Claude Code 会话，支持原生改名、模型和思考强度设置，以及[原生压缩和输入用量](../feature/2026-11-01-native-context-and-background-controls.md)。原版账号页的[WSL 显式导入](../feature/2026-12-23-rust-tauri-wsl-client-profiles.md)与[本机 Claude CLI 可选同步](../feature/2026-12-25-rust-tauri-claude-native-api.md)由 Rust 处理。旧网关控制链和真实异机仍需对照验收。
- Windows 受管 Codex CLI 的首次接入、跨路由和登录方式切换由 Rust 本机命令在正常退出后提交。运行中的 Codex Desktop App writer 仍需单独接入和验收。见[共享服务正常退出](../feature/2026-12-28-windows-codex-account-drain.md)和[原生接入提案](../../proposed/architecture/2026-11-29-codex-unmodified-native-attachment.md)。
- **开发验证**。旧客户端的原生夹具、云端浏览器夹具、旧发布检查与 Python 测试继续使用旧运行时。脚本审计将测试、解释器声明和分发流程也计入调用位置，判定退役范围时须回查调用者。

`scripts/check-rust-boundaries.cjs` 增加源码边界守卫：Rust/Tauri 源码若重新出现 `desktop.py`、`CMB_PYTHON`、`PyInstaller` 或直接执行 `python` 的进程调用，边界检查立即失败。该守卫不扫描旧 Electron 目录，避免把尚未退役的兼容链误报为新入口依赖。

## Existing decisions reviewed

- [整体 Rust + Tauri 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)继续规定 Rust 功能边界和全量迁移验收；当前 Tauri 桌面仅作本机命令宿主，不承载 Gateway，Linux `bridge-cli` 是唯一服务入口，见[当前桌面命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。
- [退役 Python Gateway 的 Direct Codex 会话连接](../simplification/2026-12-18-python-direct-codex-gateway-retirement.md)规定 Direct Codex 不回退 Python，保存历史仅只读；本审计不扩大该退役范围。
- [移除 Python Direct Codex 旧 API 退休响应](../simplification/2026-12-18-python-direct-codex-remove-legacy-api-response.md)规定旧 Direct URL 返回通用 `404`，不转发 Rust 或重放请求。
- [剥离 Python Direct Codex 会话连接 runtime](../simplification/2026-12-18-python-direct-codex-session-runtime-separation.md)规定 Hosted/账号事务仍可使用显式注入的 Python app-server adapter；这不是 Rust/Tauri 运行时依赖。
- [移除旧本机 Codex Desktop IPC 兼容](../simplification/2026-12-17-codex-desktop-retire-legacy-local-ipc.md)继续禁止旧本机 `codex-ipc` 回退；本审计不恢复该路由。

## Alternatives considered

立即删除 `desktop/`、`desktop.py`、`bridge/**` 和 PyInstaller 构建链可以最快得到源码层面的“无 Python”结果，但会同时删除仍未迁移的 Hosted Desktop、官方远控、Claude/DeepSeek/ZCode、账号维护及旧安装回滚能力，也无法替换其发布验收，因此不采用。仅在 `controller.cjs` 中把 Python fallback 改成错误可以阻止旧 Electron 运行，却会让现有 Electron 包半失效，且不能证明 Rust 已覆盖对应业务，故不提前执行。把 Rust 通过 HTTP 或子进程调用旧 Python Gateway 则能复用功能，但违反新客户端不依赖 Python 的边界，并重新引入跨运行时身份和写入重复风险，明确拒绝。

## Consequences

新 Rust/Tauri 包现在有可执行的防回归证据：它不会因旧 Electron 目录存在而加载 Python，也不会在 Rust 能力缺失时偷偷回退旧 Gateway；当前 Tauri 桌面不运行 Gateway，Linux `bridge-cli` 单独提供服务。代价是仓库短期仍包含完整的旧 Electron/Python 构建与运行时；显式运行 `desktop:legacy`、旧 Electron 安装或 Python `run.py` 仍会触达旧链，但当前默认 `npm run desktop` 已启动 Rust/Tauri，不应被描述成 Python 入口。下一步必须先把 P1 的 Electron 消费者逐项替换为 Rust/Tauri，再删除 `workerFor()` 的 Python 分支、Windows Python holder、PyInstaller extraResources 和相关 CI/安装链；P2 业务按 Claude/DeepSeek/ZCode、账号和 Hosted RPC 的 Rust 对等能力分批迁移，P3 文档与测试最后同步。

## Verification

Preview 5 工作树的 `python-residual` 统计为 803 个 Python 文件、149 个调用匹配。调用涵盖旧版发行、测试、桌面与远端操作。默认 Rust 路径通过[输入建议设置](../feature/2026-12-28-composer-suggestion-settings.md)承接 Harness 手动采样和 Claude Code 原生候选。旧宿主承担的其余预测、Hosted Desktop 和发行路径仍需按入口对照。

[Preview 4 同步](2026-12-28-upstream-preview4-rust-tauri.md)后执行 `cargo run --locked -p bridge-tools --bin python-residual`。扫描含 791 个 Python 文件和 149 处调用匹配，覆盖 Git 跟踪文件和未忽略的新文件。匹配包括测试、旧发行工作流、桌面控制器和远端操作。18 个 Rust 包另通过依赖检查。原版页面、CLI 登录与安装验收分别记录，整体退役仍受旧版业务和升级路径约束。

原 Python/Rust 运行时残留审计的隔离测试为 122 项通过、1 项平台跳过，`cargo test -p bridge-codex runtime::tests` 7 项通过。下列桌面同进程 Gateway 的测试结果是当时架构的历史验证：`cargo test --offline -p bridge-desktop` 为 12 项通过，边界检查当时确认 desktop 直接链接 `bridge-gateway`。当前 Tauri 桌面不链接 Gateway，Linux CLI 保持 Gateway 依赖；`node scripts/check-rust-boundaries.cjs` 当前 crate 数量与依赖边界应以最新代码检查为准。旧验证均为隔离合成测试，未连接真实用户 Codex 会话、SSH/WSL 目标或旧 Electron 安装。
