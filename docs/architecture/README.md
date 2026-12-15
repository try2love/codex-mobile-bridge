# 开发架构与修改导航

从本页开始找代码。运行机制与协议细节见根目录 [ARCHITECTURE.md](../../ARCHITECTURE.md)；平台修改边界见 [platforms/README.md](../../bridge/platforms/README.md)。本项目按**功能、客户端、操作系统**分别组织，共享业务只保留一份。

## 先判断要改什么

| 需求 | 首先查看 | 需要联动时再看 |
| --- | --- | --- |
| Windows 客户端安装路径、进程、启动和退出 | `bridge/platforms/windows/` | `bridge/clients/discovery.py`、`desktop_app.py`、`lifecycle.py` |
| Codex 页内 APP / CLI / WSL 接入与 Magpie | `bridge/features/endpoints/`、`bridge/clients/manager.py`、`bridge/platforms/windows/wsl.py` | `web/features/clients/client-navigation.js`、[使用说明](../wsl-codex.md)、[验证记录](windows-wsl-validation.md) |
| macOS 屏保、辅助功能、Claude 原生助手 | `bridge/platforms/macos/claude.py`、`claude-helper.swift` | `bridge/clients/claude/setup.py` |
| Ubuntu 安装发现、桌面启动和 IPC | `bridge/platforms/linux/`、`platforms/posix/` | [Linux 说明](../linux.md) |
| 本机 Linux Codex 权限能力、侧边聊天权限确认 | `bridge/features/sessions/linux_permissions.py`、`linux_side_chat.py` | `bridge/clients/codex/catalog.py`、`web/features/chat/permissions.js` |
| 某个客户端的消息、权限、模型、账号 | `bridge/clients/codex/`、`claude/`、`deepseek/` | `bridge/clients/manager.py`，对应 Web 功能模块 |
| 登录、配对、可信手机 | `bridge/features/auth/` | `bridge/api/httpd.py`，`mobile/` 的原生持久化 |
| Codex 账号切换、API、额度、模型列表 | `bridge/features/accounts/` | `bridge/clients/desktop_app.py`，`web/features/accounts/` |
| 本机 CLI 接入保存、选择与核验 | `bridge/features/accounts/cli_access.py`、`cli_sync.py` | `bridge/clients/claude/cli_session.py`，`web/features/accounts/cli-access.js` |
| CLI 原生接入与 SSH 发现 | `bridge/clients/codex/app_server.py`、`cli_session.py`、`remote.py` | `features/sessions/store.py`、`app/service.py`；[接入边界](../codex-cli.md) |
| Windows Codex SSH owner 与远端原生回退 | `bridge/clients/codex/remote_desktop.py`、`desktop_host.py` | `bridge/platforms/linux/codex_socket_proxy.py`、`remote.py`；[路由与验证记录](../../.agents/notes/implemented/bug-fix/2026-12-14-windows-hosted-ssh-thread-routing.md) |
| 会话历史、审批、计划/目标、侧边聊天 | `bridge/features/sessions/` | `bridge/app/service.py`，`web/features/chat/` |
| 各接入的新建项目、目录浏览与登记 | `bridge/features/sessions/create.py`、`projects.py`、`bridge/clients/manager.py` | `web/shared/project-picker.js`、[新建项目聊天](../project-chats.md) |
| 新建聊天的模型、思考强度与同账号缓存 | `bridge/features/sessions/creation_models.py`、`bridge/features/accounts/models.py` | `web/shared/creation-model-picker.js`；原生首条输入配置仍归各客户端适配器 |
| 共用会话菜单、原生改名与项目、Bridge 显示分类 | `web/features/chat/session-menu.js`、`bridge/features/sessions/organization.py`、`display_metadata.py` | `app/service.py`、`features/endpoints/wsl.py`；`sessions/store.py` 读取原生项目归属 |
| 文件、图片、上传下载、Git | `bridge/features/workspace/` | `web/features/workspace/`、`web/shared/image-viewer.js` |
| 源码高亮、PDF/HTML 预览与全屏、目录返回 | `web/features/workspace/` | `bridge/api/html_preview.py`、`httpd.py`、原生手机导航；[模块约定](../../web/README.md#文件阅读模块) |
| 聊天与 Markdown 文件中的 Mermaid 图表、源码和全屏 | `web/shared/mermaid-*.js`、`markdown.js` | `bridge/api/mermaid_render.py`、中继与 iOS 子页面导航；[模块约定](../../web/README.md#mermaid-preview) |
| Codex 聊天内 visualize 交互图表 | `web/shared/visualize*`、`bridge/features/workspace/visualize.py` | `bridge/api/visualize.py`、`app/service.py`、中继及 Android/iOS 预览导航 |
| Claude 手动额度与成功查询快照 | `bridge/clients/claude/accounts.py` | `web/features/accounts/client-accounts.js`；[决定与边界](../../.agents/notes/implemented/bug-fix/2026-10-12-keychain-access-and-manual-quota.md) |
| 终端会话与命令 | `bridge/features/terminals/manager.py` | `bridge/platforms/windows/terminal.py`、`posix/terminal.py` |
| 通知、后台巡检、事件游标 | `bridge/features/notifications/` | `desktop/features/notifications/`，`mobile/android/`、`mobile/ios/`；[云通知与本地审批](../cloud-relay.md) |
| 局域网、域名、SSH、Tailscale、中继连接 | `bridge/features/network/` | `desktop/features/connections/`，旧独立服务 `relay/`；[hosted/selfhost 加密云接入](../cloud-relay.md) |
| 网关更新或 Codex 更新 | `bridge/features/updates/` | `desktop/features/updates/`、签名与构建脚本 |
| 共享聊天功能、应用切换 | `web/features/chat/`、`web/features/clients/` | `web/shell/` |
| 窄屏、横屏、宽屏分屏 | `web/layouts/` | 工作台自身标签/草稿状态仍归 `web/features/workspace/` |
| 浏览器与手机 App 的差别 | `web/hosts/` | `mobile/shared/web/` 共同注入脚本 |
| Android 原生菜单、返回、下载、通知 | `mobile/android/` | 可选推送壳 `mobile/android-push/` |
| iOS 原生菜单、导航、下载、通知 | `mobile/ios/` | Xcode 的 Sources/Resources 与 `WebScripts.swift` |
| HarmonyOS 实验客户端、离线归档与历史传输 | `mobile/harmony/` | `scripts/prepare-harmony.py`、`mobile/shared/web/`；[能力与验证边界](../../mobile/harmony/README.md) |
| 桌面网关页面与模块排布 | `desktop/shell/`、`desktop/features/` | `desktop/index.html`、`main.cjs`、`preload.cjs` |

## 目录与职责

```text
run.py / desktop.py / stop.py     稳定的命令入口
bridge/
  app/                           启停、主服务与功能组装
  api/                           HTTP 路由、请求校验、固定静态资源路由
  features/                      共享业务规则
    auth/ accounts/ sessions/ workspace/ terminals/
    notifications/ network/ updates/
  clients/                       客户端协议与数据格式
    codex/ claude/ deepseek/
    manager.py                   多客户端配置、读请求合并与写操作记录
    discovery.py                 合并安装、登录、能力与运行状态
    desktop_app.py / lifecycle.py 归属核验与安全启停协调
  platforms/                     与操作系统直接交互
    windows/ macos/ linux/ posix/
  resources.py                   源码/冻结运行时的资源定位
web/                             Web 与手机共享聊天界面
  shell/ features/ shared/        共享功能与页面组织
  hosts/                         browser / iOS / Android 宿主适配
  layouts/                       紧凑 / 中等 / 宽屏与容器分屏
desktop/                         桌面网关外壳及功能页面
mobile/
  ios/ android/                  各平台原生壳、扫码、通知、下载
  shared/web/                    两端共用、随 App 打包的注入脚本
  android-push/                  Android 可选推送构建配置
relay/                           独立中继服务及管理页面
scripts/                         测试、构建、验证和受控烟测入口
tests/                           Python 与 Node 回归；browser/ 单列浏览器夹具
```

`features/` 回答“业务允许做什么”；`clients/` 回答“怎样与某个客户端交换状态和命令”；`platforms/` 回答“这个系统如何发现、启动、退出或通信”。具体平台模块不得反向导入 `clients`、`features` 或 `app`。平台目录中的 `AGENTS.md` 会给在相应系统上工作的 Codex 提供约束。

下面是阅读调用链的示意，省略了模块之间已有的协作依赖：

```mermaid
flowchart TD
  UI[Web / 手机界面] --> HTTP[api: HTTP 与认证边界]
  Desktop[桌面网关 IPC] --> App[app: 服务组装与生命周期]
  HTTP --> App
  App --> Features[features: 账号 / 会话 / 文件 / 通知等]
  App --> Clients[clients: Codex / Claude / DeepSeek]
  Features --> Clients
  Clients --> Platforms[platforms: Windows / macOS / Linux / POSIX]
```

## 顺着一个请求阅读

**Codex 会话发送：**`web/shell/app.js` 组织请求，`api/httpd.py` 验证登录与 CSRF，`app/service.py` 解析会话和原桌面 owner，`clients/codex/ipc.py` 发送受限协议消息，`clients/codex/transport.py` 选择本机的套接字或 Windows 命名管道。消息/审批规范化在 `features/sessions/model.py`，历史在 `store.py`，时间线在 `timeline.py`。

**Claude/DSH 会话操作：**共享页面模块 `web/features/clients/desktop-sessions.js` 调用 HTTP，`clients/manager.py` 处理客户端启用状态、并发只读合并及写入记录，再调用对应 `adapter.py`。Claude 的 mailbox 与 `connector.js`、DSH 的 `host.mjs` 是实际连接协议边界。某种模型或权限差异应在其客户端适配器内处理。

**新增 Agent 的共用边界：**消息展示、任务状态、附件预览和文件定位优先复用 `web/features/chat/`、`web/shared/` 与 `bridge/features/` 中的现有功能。ZCode Mac Test 接入也遵循这一边界，模型、Skill、提醒与账号事务见 [共享能力记录](../../.agents/notes/implemented/feature/2026-10-31-zcode-shared-capabilities.md)。适配器转换原生数据、报告已核验能力并执行原生操作；共享组件依据能力与规范化数据工作，不按 Agent 名称复制流程。已有共享任务状态入口是 `renderChatProgress`，规则见 [共用原生任务状态提示](../../.agents/notes/implemented/feature/2026-10-29-shared-chat-progress.md)。尚未核验的原生能力必须保留限制，不能由共享层推测实现。

消息排队、旧版未确认记录恢复和各接入支持范围见 [消息管理](../message-management.md)。

历史首屏与实时控制的拆分、各接入分页能力及本地验证范围见 [历史与控制拆分](history-control-separation.md)。

**扫描与启停：**`clients/discovery.py` 调用选中系统的 `discovery.py` 并补充账号、接入和能力信息；`desktop_app.py`/`lifecycle.py` 保留任务及进程归属规则，平台 `desktop.py` 只执行原生查询或启动退出。展示刷新可以共用一次进程清单；关闭、恢复和账号切换必须重新核验。

**客户端启停交互：**`web/features/clients/client-lifecycle.js` 统一 Web、手机和桌面网关的退出选择；客户端页面负责进度与结果展示。`clients/manager.py` 区分关闭接入、正常退出和明确确认的 Windows 强制退出。强制退出不作为正常退出失败后的自动回退，原生实现仍核验目标身份和当前桌面会话。

**Windows 原生入口：**`platforms/windows/discovery_ext.py` 读取注册安装信息；`session.py` 核验桌面可交互状态；`claude.py` 管理原生助手回执和 profile 发现，`claude-helper.cs` 操作指定窗口；`codex_quit.py` / `codex-quit-helper.cs` 与 `dsh_quit.py` 实现客户端正常退出；`force_exit.py` 负责显式强制退出的进程核验。连接重试、取消和任务规则仍在客户端层，不能移入原生助手。

**SSH 工作区：**`app/service.py` 通过 `clients/codex/remote.py` 发送实际 Python 源码到所选远端。远端没有安装本项目包；`source_text()` 读取的模块必须仍可独立运行。Windows 网关连接 Linux 主机时，不能根据本机 Windows 选择远端终端实现。

## 在单个系统上针对性开发

以 Windows 专项修复为例：先阅读 `bridge/platforms/windows/AGENTS.md`，定位命名管道、进程发现或窗口助手。若接口和返回语义不变，只修改该目录及对应测试。不要为了本机测试通过，把其他系统实现替换成 Windows 分支，也不要在共享账号/任务流程内新增平台绕过。

如果改变了共享接口，应同步共享调用者及另外两个系统的实现/合约测试。操作系统相同不代表分发渠道、安装目录、架构、客户端版本相同：保留 MSIX、AppImage、符号链接等既有发现与核验逻辑。Linux 当前可以发现 Claude，但自动连接仍为不支持；目录存在不等于三平台能力完全一致。

在不同电脑上基于同一个确认过的提交创建短期专题分支，例如 `fix/windows-client-discovery`、`fix/linux-terminal`。每个提交只做一个明确改变，记录测试平台、客户端版本和限制；回合并时逐项审核共享层的修改。不要维护三份长期分叉的公共业务代码。

## 新增或调整功能时

1. 在上表定位业务目录；先阅读已有请求与状态流，优先复用组件。
2. 若是客户端协议差异，修改对应客户端目录；若是系统调用差异，修改平台目录；HTTP 入口只负责校验与分派。
3. 保留写入结果未知、不自动重放、任务保护、认证/CSRF、原会话 provider/cwd/owner 等规则。
4. 更新对应测试和功能说明。改公开请求格式时，检查桌面、Web、Android/iOS 及中继消费者。
5. 运行范围匹配的测试，再按 [验证说明](../../tests/README.md) 做必要的共同回归。报告静态检查、模拟测试、真实平台测试和打包测试各自的结果。

## 资源与兼容性

- 外部入口 `run.py`、`desktop.py`、HTTP URL、配置和数据格式保持不变。内部 Python import 已改为新目录，没有旧模块别名层；项目外自写脚本若直接导入旧内部模块，需要参考 [路径对照](path-map.json) 更新。
- `web/assets.json` 映射单一文件或按声明顺序组合的 CSS 源文件；`bridge/api/assets.py` 的固定白名单决定可公开访问的 URL。新增映射不会自动开放任意文件。中继使用同一映射。
- `scripts/gateway-resources.json` 列出必须随网关分发的 SSH 源文件、连接脚本和许可；移动它们时同步清单。CA 证书仍按 TLS 模块的相邻位置分发。
- 桌面页面直接引用一部分 Web 共享文件，需同时更新 `desktop/index.html` 和 `package.json` 资源清单；不要把磁盘路径改动误用为浏览器公开 URL 改动。
- 客户端管理页面、顶部切换菜单和底部导航按接入实例 ID 复用，配置内创建的项目与聊天归该实例；详见[共享客户端外壳](../../.agents/notes/implemented/architecture/2026-11-02-shared-client-shell.md)。
- 独立 Desktop 配置的目录身份、登记与冲突规则归 `features/clients/instances.py`，原生路径和懒加载执行上下文归 `clients/profiles.py`、`clients/instances.py`。HTTP 以 `family + entry` 选择同一账号、附件与工作区上下文；Web 草稿和通知跳转保留完整实例 ID。ZCode 仅保留默认配置；默认入口不受额外登记损坏影响。支持范围与验证边界见[独立客户端实例](../../.agents/notes/implemented/architecture/2026-11-05-independent-client-instances.md)。
- 本机 CLI 接入由网关管理。默认 Codex CLI 与 Desktop 共用原始 `CODEX_HOME`；独立 Codex 客户端复用同一 Bridge、账号管理与聊天组件，以入口 ID 隔离配置目录、账号和远程导航（详见[独立客户端管理](../../.agents/notes/implemented/feature/2026-11-02-independent-codex-management.md)），切换使用账号存储与原生配置核验；Claude Code API 凭据保存在网关私有目录，选择时更新原始 Claude 配置目录中的认证环境项，保留该目录的会话历史与其他设置。
- 资源路径回归会在无本地 `bridge` 包的隔离 Python 中执行 SSH 源码定义；这不等于真实 SSH、冻结程序或原生助手已验证。

## 本轮保留的边界

依赖方向由 `scripts/check-boundaries.py` 和 `tests/test_module_boundaries.py` 自动检查。平台禁止反向依赖；功能和客户端层不得新增应用/HTTP 依赖，provider 不得新增相互引用。既有 22 条边保存在 `dependency-exceptions.json`，每条带文件、符号和原因；新增违规或遗留无效例外都会失败。此门禁控制依赖增长，不代表既有耦合已消失。开发流程见 [CONTRIBUTING.md](../../CONTRIBUTING.md)。

这次整理已经拆出可独立维护的系统实现，重排了功能与客户端模块。`app/service.py`、`api/httpd.py` 和部分页面组织文件仍较大，保留既有业务入口有助于控制回归。后续应沿真实功能需求逐块抽取，避免单纯按行数切文件。

一次性命令执行的 `CommandJob` 仍在终端功能模块内保留系统分支，以保持 SSH 源码自包含；桌面 Electron 主进程内也保留窗口/系统菜单的现有分支。目录划分并不意味着所有 `sys.platform`/`process.platform` 判断已消失。移动端已合并共同注入脚本并分离原生资源加载职责；原生控制器仍保留既有导航和安全回调，避免为了目录分类扩大行为改动。

初次整理的归档、可比结果与未验证范围见 [目录重组验证记录](refactor-verification.md)；后续 iOS/Android 与宽窄布局区分见 [界面分层验证记录](surface-verification.md)；Windows 分支整合见 [合并验证记录](windows-integration.md)。

后续 Windows/Linux 实测分支的来源、修改边界和本地回归见 [平台验证分支整合记录](platform-validation-integration.md)。

## 四种访问界面的修改边界

“iOS/Android/浏览器”和“紧凑/中等/宽屏”是独立维度，不维护四份聊天业务代码。手机浏览器仍是浏览器宿主；平板和折叠屏中的 App 可以采用宽屏布局。页面尺寸改变时保留现有会话、草稿、标签、阅读位置和用户分屏选择。

- 修改仅 iOS 的行为：从 `mobile/ios/AGENTS.md` 开始；Android 同理。
- 修改两端共同的原生菜单让位或剪贴板脚本：从 `mobile/shared/AGENTS.md` 开始；源码只存一份，两端构建清单都引用它。
- 修改窄屏/宽屏排布：从 `web/layouts/README.md` 开始；不能靠宿主或设备型号判断可用空间。
- 修改浏览器/App 的功能入口差异：从 `web/hosts/README.md` 开始；宿主提示不提供原生权限。

CSS 按有序源清单在内存中组合，保留原公开样式 URL 与级联顺序，不生成打包文件或增加每个片段的 HTTP 请求。缓存按源文件的修改时间和大小失效，编辑源码后仍可刷新验证。共享原生脚本的来源对照见 `mobile/source-map.json`。
