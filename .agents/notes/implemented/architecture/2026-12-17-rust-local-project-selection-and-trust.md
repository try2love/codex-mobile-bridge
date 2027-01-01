# Agent Note: Rust 本机 Codex 项目选择与信任

Status: implemented

## Problem

Rust Gateway 起初只显示已在 Codex App 登记且已信任的项目，无法承接旧客户端的本机目录选择、持久登记和明确授权流程。仅复制旧 API 接口会允许客户端路径绕过身份核验；把目录浏览暴露给 LAN 又会泄露本机文件系统结构。

## Decision

Gateway 复用现有 `BridgeProjectPicker` 和 `/api/projects`、`/api/projects/browse`、`/api/projects/trust` HTTP 路径。项目浏览、登记与信任仅对 loopback listener 开放，并继续受 Host、Origin、登录和 CSRF guard 保护。LAN listener 返回空项目列表和 `canBrowse:false`，不能枚举本机文件系统或启动项目 helper。

浏览端点只枚举用户选择路径的直接子目录，不返回文件内容；路径须为本机绝对路径且不含 `..`、UNC/device path 或控制字符。新目录只能由浏览器在身份仍匹配的父目录下单层创建，并拒绝现有路径、链接和重解析点。浏览响应使用 opaque 文件系统对象身份字符串；服务端接受旧 Rust opaque 字符串和旧 `{cwd,device,inode}` identity 对象，若旧浏览器已将超出 JavaScript 安全整数范围的设备/索引号舍入，则拒绝该 token，不削弱身份复核。`POST /api/projects` 只登记已存在目录；`createDirectory:true` 因缺少父目录身份而明确拒绝，客户端须先通过目录选择器创建并选择目录。

已选目录写入 Gateway 私有资料目录的版本化 `projects.json` 注册表，Bridge key 绑定规范路径和目录对象身份；列表稳定返回该 key，不能用 Codex 原生 ID 替换它。原生项目 key 只包含路径、对象身份和原生 ID 的 SHA-256 摘要，避免将 UUID 编码放入 key 后超过注册表查询上限。客户端只能提交注册 key，不能在创建 API 中提交 cwd、原生 ID 或配置层版本。列表将已存注册项目与受信任的原生 `project/list` 项目合并，并以 `nativeProject` 区分目录已登记与 Codex App 已登记；登记 key 与原生项目 ID 是不同事实。

信任使用两阶段请求：第一阶段只读检查并返回绑定项目 key、规范路径和对象身份的确认摘要；用户明确确认后，服务端再次核验身份和唯一启用的非 profile Codex user config layer 版本，只对精确 JSON-quoted `projects.<cwd>.trust_level` 写入 `trusted`，采用 `replace`、`expectedVersion` 和 `reloadUserConfig`，随后回读确认。配置层缺失、歧义、不可写或没有版本时 fail closed；写结果未知时不自动重放。

目录登记、Codex 信任与 Codex App 原生项目登记是不同事实。Gateway 不直接修改 Codex 全局状态或伪造 `project/list` 记录。项目聊天创建按 Bridge key 重读目录身份、原生项目列表和信任状态；只有唯一匹配精确根目录与对象身份的原生项目才能把 app-server `id` 传给 `thread/start.projectId`。零匹配提示用户先在 Codex App 登记该目录，多原生 ID 匹配时拒绝歧义。

## Alternatives considered

Tauri 原生目录选择器加私有 IPC 可缩小浏览器权限，但当前 Tauri 管理窗口与独立浏览器中的 Web 工作台没有目录选择请求/应答通道；先构建该通道会扩张本轮跨进程协议。现有 Web 选择器已具备确认交互，故先复用经过 loopback、同源认证和 CSRF 约束的接口。

让 `/api/sessions` 接受客户端 cwd 可以省去项目注册表，但会绕过项目 key、稳定目录身份与原生信任验证，因此不采用。直接编辑 `.codex-global-state.sqlite` 或 Codex App 全局状态可以让项目立即显示，却绕过 App 原生合并和广播，也不能证明 app-server `project/list` 已登记，因此不采用。让创建入口按目录名或第一个同路径原生项推断 `projectId` 可以减少错误提示，但会在多个项目指向同一路径时默选错误身份，因此拒绝。登记接口直接创建末级目录可复用旧 `createDirectory` 语义，但没有身份绑定的父目录 token；目录选择器已经提供安全的新建交互，故注册接口拒绝该变体。

## Consequences

Windows 本机工作台现在可浏览并登记目录、显式信任工作区，并在真实 Codex App 原生项目列表唯一确认后创建空聊天；旧 Picker identity 对象仍可回传并验证，安全整数范围外拒绝。隔离的 Rust 注册表不等同旧 Python 项目存储迁移，当前通过 Rust 注册的目录在 Python 版本中不可见；两版不得共享资料目录并同时写入。代价是旧的 `createDirectory:true` 直接登记变体不兼容，用户必须先经 Picker 创建目录；信任成功仍不保证 Codex App 已登记项目，未出现在原生 `project/list` 的项目不能创建。Codex 配置 schema、Windows/macOS/Linux 原生 app-server 行为仍需实机验证。

该决定部分扩展[本机 Codex App 创建与项目关联](2026-12-17-rust-codex-independent-app-creation.md)，并沿用[Codex 项目信任流程](../feature/2026-10-29-codex-project-trust.md)中的显式用户确认。它在总迁移提案中承接[Rust + Tauri 迁移路线](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)；三篇分别保留项目选择、会话创建与全局迁移的职责。

## Testing

Windows Gateway 单元/API 回归覆盖浏览和单层创建、注册与 nativeProject 区分、UUID 原生 key 信任/创建、旧 identity 精度边界、用户确认及精确配置写入、配置层缺失和歧义、未知写不重放、目录替换、原生项目唯一映射与无原生 ID 拒绝、LAN 拒绝及远程 CLI 明确未实现。`cargo test --workspace` 109 项通过、1 项忽略；目录/创建相关 Web 定向回归 295 项通过。完整前端回归 2,425 项通过、1 项因 Windows 环境缺少 `python3` 命令失败、9 项跳过。fake app-server 和本机编译不能替代已安装 Codex App 的真实配置写入和桌面目录登记验收。
