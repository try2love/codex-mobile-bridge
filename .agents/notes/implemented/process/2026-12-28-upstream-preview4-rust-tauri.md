# Agent Note: 同步 2.2.4 发布线到 Rust/Tauri 迁移分支

Status: implemented

## Problem

同步时上游默认分支停在 2.2.3，用户指定的发布分支和标签均指向 `bdb512f9d5b21d4b34bae62347c887a8575ea32f`。相对本地起点 `f1830dd3`，发布线增加了 347 个提交。原版桌面控件、会话恢复、移动认证和更新流程同时发生变化。直接套用发布线会引入已经退役的 Direct CLI 入口，单独拷贝前端又会让 WebKit 在兑换链接时收到 403。

## Decision

在独立工作树合并迁移快照 `d803c4e1` 与发布提交，保留双亲历史。更新目标分支前用临时 Git 索引核对原工作树、快照和用户暂存区。按[统一维护范围](2026-11-30-unified-maintenance-scope.md)核对本机、直连与云共享资源。Tauri 继续使用[原版桌面](../simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)和本机命令。Linux `bridge-cli` 独立持有服务。

Windows 原版账号页保留[原生接入选择](../feature/2026-12-28-windows-codex-native-selection.md)、同一路由切换和恢复回执。原生路由夹具按回合 ID 等待完成，读取中间状态时只重读同一回合。每次派发必须恰有一条模型 POST。原有 Desktop owner 的压缩预检核对 owner 与待发送账本，任务继续携带同一个中断回合。普通 Desktop IPC 沿用原协议。

局域网由 Rust 网关签发每个私网地址的 TLS 证书。明文服务仅接收无 Cookie 的证书引导请求。设备请求证明绑定精确来源、方法、路径及查询、实例和一次性随机数。WebKit 在全页 `no-referrer` 策略下会把签名 POST 的 Origin 序列化为 `null`。签名请求限定同源并禁止重定向，引用地址仅含本站根地址，服务端仍检查精确来源。旧 Rust 可信设备首次补绑需要在本机选择该设备并输入手机显示的六位码。见[认证账本](../architecture/2026-12-19-rust-auth-access-state.md)和[控制台设备管理](../feature/2026-12-25-rust-cli-device-access.md)。

移动离线壳与网关共用渲染模板和 CSP。Rust 构建工具使用 `quick-xml` 读取 Android 颜色和图标资源，使用 `regex` 提取 Java 翻译条目。依赖检查只在构建工具中登记这两项，生产 crate 继续独立于构建工具。

## 2.2.4 发布分支

上游默认分支的站点文档提交 `74a2802f` 通过 `7f57e2f7` 合入当前迁移工作树，变更仅含站点产品介绍、连接指南和图片。该次同步没有覆盖未提交的 Rust/Tauri 迁移改动，合并后上游落后为零；运行链仍按各自源码和产物验证。


当前迁移分支已合入发布线 `02d61f4d`，合并提交为 `6bc2dc33`。上游默认分支的正式版合并 `d4ed3754` 经 `452c9043` 合入；该次同步没有文件内容差异，现有未提交迁移改动保留。输入建议恢复、Tab 采用和中间回复的三个动作使用原版资源。Windows 本机程序路径、默认客户端页签和 Harness 状态按原页面契约补齐；Linux 订阅与正文窗口的 Rust 实现分别按会话代次及正文版本核验，不借用旧 Python 适配器。

发布线新增、删除文件的完整正文修正由 Rust 的[已保存文件审阅](../../implemented/feature/2026-12-29-rust-codex-recorded-file-review.md)接入原版工作台。补丁来自已核验的原活动，不从工作区重建。上游历史与退出时钟的两组 Python 定向回归共 16 项通过；Rust 对等能力另验本机、HTTP 和独立助手。

在 Preview 5 之后合并 release/v2.2.4 的 15 个提交到 94f86948。按文件核对暂存区与工作树，将已验证过的本地迁移作为独立父提交。原桌面、网页和移动资源沿用发布分支。Windows 可执行文件核验、组件状态、升级基线和会话事件需要逐项转到 Rust 入口。

Windows 原生助手共用 executable-identity.cs。跨包目录联接检查运行映像时，Claude 继续核验同一桌面会话及进程启动时间。Rust 构建工具和 Tauri 内嵌助手使用同一编译参数。升级验收入口按 2.2.4 检查版本与提交，十三个基线包含 Preview 5 的安装器和 Windows ZIP。来源检查只增加上游明确列出的硬链接测试文件。

上游手动插件允许按请求协商修订。迁移分支采用[当前协议](../simplification/2026-12-28-current-ai-protocols.md)，只允许协议 1 修订 15，安装和运行端都需要匹配，独立插件的退出操作由宿主负责。内置运行时按[独立插件来源](../architecture/2026-10-29-dsh-plugin-source-boundary.md)核对固定提交，导出操作与切换档案分别处理。原生事件仅用于唤醒核验，读取仍要通过会话绑定和访问检查。

## Preview 5

发布线在 Preview 4 后经 41 个提交到达 `0af6ea8d`。迁移分支保留原版桌面、网页和移动资源，继续将旧 Direct CLI 写入口排除在分发之外。输入建议沿用[空草稿边界](../feature/2026-12-28-suggestion-draft-boundary.md)和[单次授权](../feature/2026-12-27-composer-suggestion-consent.md)。仅有历史读取权限的 Rust 适配器不能借用旧宿主发起采样，不能把普通发送当成建议请求。

当时的 Harness 报告修订 13。安装来源按[插件身份](../architecture/2026-12-09-dsh-installation-provenance.md)核验，避免把旧清单和新脚本拼接成可写包。历史包升级沿用[发布包验收](../testing/2026-11-18-published-package-upgrade.md)的同平台原始资产和摘要，验收工具识别 12 个历史版本。移动验收由 [Rust iOS 驱动](../testing/2026-12-24-rust-ios-test-drivers.md)组装生产 Swift 片段，并在回环接口上核验新版收件箱请求。

后续提交 `0af6ea8d` 核对 Codex 初始化确认框里的优先恢复、任务保护和资料保留说明。差异核验只增加 `tests/browser/codex-initialization.browser.js` 这一个精确路径。Rust 工具保留对未登记夹具、产品代码和重命名来源的拒绝，避免沿用已移除的 Python 入口。

## 关联决策审计

[整体迁移方案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)仍覆盖跨平台交付和剩余业务。[Python 残留审计](2026-12-19-python-runtime-residual-audit.md)和[Direct 退役](../simplification/2026-12-18-python-direct-codex-gateway-retirement.md)继续约束旧入口。上游 [SSH Desktop 重连](../bug-fix/2026-12-12-ssh-desktop-native-reconnect.md)依赖已经删除的 CLI 生命周期控制器。保留原 Desktop owner 的检查及同 ID 历史读取，舍弃无调用者的 Python socket 代理、原生替代写入者和后台重连。网关的[受管 SSH](../architecture/2026-12-23-rust-linux-cli-ssh-readonly-helper.md)保持只读。没有需要归档的同目标决定。

[旧 Profile 导入](../feature/2026-12-22-rust-cli-legacy-profile-import.md)只允许在本机确认后读取白名单字段。Python 旧登录文件、局域网私钥和绑定均留在来源目录。跨目录导入登录关系与[产品身份迁移](../../proposed/architecture/2026-12-22-rust-tauri-product-identity-profile-transition.md)一起验收。正式渠道沿用[已发布包升级](../testing/2026-11-18-published-package-upgrade.md)的独立矩阵。

## Alternatives considered

逐个挑选提交可先交付单项修复，但容易漏掉关联的资源、安装器和协议变更。直接在原工作树更新再覆盖迁移文件能节省一份工作副本，但无法独立验证重叠的删除、重命名和未提交文件。恢复旧 Python CLI 代理可直接运行上游重连夹具，却会让同一历史记录出现第二个可写入口，破坏 owner 与回执约束。

## Consequences

原版桌面和手机页面继续共用资源，Linux 网关有独立的局域网认证路径。浏览器需要信任该资料的证书，升级前缺少设备密钥的手机还需要操作者在场。正式旧包升级、旧 Python 设备在不同资料目录间的迁移、真机通知、真实异机与 macOS 验收分别保留。旧 Electron/Python 发行工具仍在使用，退役进度按运行链审计记录。

## Preview 5 验证

Windows 重新生成内嵌资源后，原版桌面 Node 测试通过 2856 项，跳过 13 项。首次运行的 ZCode 资源逐字节比较因工作树换行不同失败。重建后源文件与嵌入文件 SHA-256 相同。旧版 Hosted Desktop、原生压缩和建议授权分别通过 70、15、11 项。旧版 Antigravity 锁测试在共同回归中报错，独立复测 13 项通过。

Debian WSL x64 的发布包经 SHA-256 校验和实际解包，从 `start-linux.sh --cli` 运行。Chromium、WebKit 的宽窄屏会话、终端与传输，HTTPS 配对、设备撤销、重启和旧登录确认均通过。SSH 助手通过本机模拟传输验证，Harness 和 Antigravity 使用隔离的协议夹具。

## Preview 4 验证

Windows x64 在隔离资料运行原生 Codex app-server 和回环模型服务，覆盖中断恢复、两种 provider 的新会话及已有会话。Tauri 候选两次启动都能操作原版控件，网关操作禁用，进程无监听端口且关闭后正常退出。未签名 NSIS 在隔离目录通过安装、已发布 2.2.2 升级、备份变更拒绝、回滚、首次改名后故障恢复、卸载和用户文件保留。

Debian WSL x64 执行 `cargo test --locked -p bridge-cli -p bridge-gateway -p bridge-storage`，通过 322 项，忽略 2 项。`node scripts/smoke-rust-web.cjs` 覆盖 Chromium 与 WebKit 宽窄屏的 WebSocket、SSE、文件传输、终端与控制台生命周期。`bash scripts/smoke-rust-pairing.sh` 在隔离网段校验证书引导、浏览器兑换、证明重放拒绝、路由续绑、跨进程代次、旧设备审批和逐设备撤销。旧设备由停服后的合成 SQLite 记录构造。Node 使用引导取得的根校验实际服务器证书，两个浏览器用临时上下文模拟已信任根。

`npm run test:desktop` 通过 2815 项，跳过 13 项。移动共享模块通过 Windows 构建检查与 5 项渲染入口测试。模块依赖按 `node scripts/check-rust-boundaries.cjs` 和 `npm run test:boundaries` 校验。

Windows 检出的 `Cargo.toml` 在 WSL 构建副本中保留 CRLF。助手打包脚本允许节名和版本值之后的空白，继续核验完整三段版本、文件大小和摘要。`bash tests/fixtures/linux-packaging.sh .` 用 CRLF 清单覆盖 x64 和 ARM64 模拟打包。Debian x64 的 `bash scripts/cargo-linux.sh package-linux cli` 产出真实归档。校验摘要并解包后，`start-linux.sh --cli` 通过上述工作台和配对两组 `--packaged` 验收，包含本地模拟 SSH 传输、助手复用、Antigravity 和 Harness 夹具。

旧网关重启夹具指定隔离目录中的缺失 Codex 路径，避免自动发现本机客户端。等待退出和删除临时目录均保留失败检查。此前延后五秒清理仍遇到 Windows 目录占用。隔离运行时后 `test_network_settings_restart.py` 的 8 项用例均通过。
