# Agent Note: Rust Codex 只读账号活动身份端点

Status: implemented

## Problem

旧 Python `/api/accounts` GET 同时承载保存账号、切换、额度、桌面管理和当前登录身份。Rust/Tauri 目前只能通过主窗口命令读取脱敏活动身份；网页或手机兼容请求没有 Rust 只读端点，直接迁移完整账号事务会越过凭据和活跃进程安全边界。

## Decision

Rust Gateway 增加已认证的 `GET /api/accounts` 只读端点，仅接受默认或 `entry=desktop` 的本机 Codex 请求；WSL/SSH/其他 entry 明确返回不支持。该 HTTP 契约仅由 Linux `bridge-cli` Gateway 承载，不是 Tauri 桌面 API。端点从当前 Gateway 的 `bridge-codex` identity snapshot 读取 `status/kind/name/email/planType/profile/provider/model` 等已脱敏字段，返回稳定的 `{readOnlySnapshot:true, accounts:[atMostOneReadOnlyRow], current, canSwitch:false, canManageDesktop:false}` 兼容 envelope。单行 ID 使用非机密 identity scope 的版本化摘要，外部 profile 保持 `kind/profile/provider/model`；它不读取或返回 API key、token、base URL、完整配置、保存账号列表、个人额度或路径，也不写配置、不启动 daemon、不切换 provider/账号。工作台用 `resetForecast=1` 和 `resetForecast=refresh` 按需读取[重置动态](2026-12-29-rust-account-reset-outlook.md)。提醒字段只接受公共事件设置。

普通 GET 仍由网关登录、IP allowlist 和同源 guard 保护；Codex 入口关闭或活动身份无法从已运行的原生 app-server 读取时返回服务不可用。早期 Tauri 主窗口 `accounts` action 与 HTTP route 共用身份白名单的接线不再代表当前桌面实现；当前 Tauri 只读身份由本机 `codexIdentity` 命令独立读取，见[桌面命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)和[Windows Rust 只读账号预览](../process/2026-12-20-windows-rust-readonly-account-preview.md)。

原版聊天工具栏调用 `GET /api/account?cached=1`，手动刷新使用 `cached=0`。省略该参数也会刷新。这个单数路径只返回 `visible`、`accountKey`、`updatedAt` 和 `limits`，非 ChatGPT 身份仅返回 `visible:false`。未知参数、重复参数、其他入口及写操作均拒绝。原版工具栏的浏览器夹具替换了该请求，即使生产网关缺少路由也能显示测试额度，故另从发行包检查真实路由。

登录、IP、同源和 Codex 入口校验与账号列表共用。`POST /api/accounts/details` 的 usage 分支与聊天工具栏使用同一份[只读额度](2026-12-20-rust-tauri-active-codex-quota-snapshot.md)。请求可能等待另一个额度读操作，返回前再次核对原生 owner、活动账号、入口开关与网关登录有效性。缓存命中也要经过这些核对。已注销的登录无法复用新登录的结果。

## Alternatives considered

立即搬运 Python `Accounts.public()` 会要求同时迁移密钥存储、导入、切换、额度和运行时重启，容易让只读网页获得写能力，拒绝。继续只提供 Tauri action 最安全但无法覆盖现有 HTTP 只读调用，故先增加最小兼容端点。把保存账号文件扫描结果伪装成当前身份会误把缓存当作活动 owner，拒绝；当前只信任原生 app-server identity snapshot。

把账号详情原样交给工具栏可以少做一次投影，却会把邮箱、档案与账号管理字段送进聊天缓存。仅传展示字段能让原版工具栏与账号页共享读数，保留各自的数据边界。

## Testing

- `cargo test --locked -p bridge-gateway quota` 检查单数路径的登录、查询、方法、禁用状态、缺失运行时和响应白名单。发行包用 `node scripts/smoke-rust-web.cjs --packaged` 检查未登录、隔离目录缺少原生 owner、越界入口和禁止缓存。浏览器展示另由 `tests/browser/quota-rings.spec.cjs` 覆盖。

- Gateway 合成回归验证 `entry=ssh` 和非法 `resetForecast` 均拒绝，不触发身份读取或写操作。
- `cargo test --offline --locked -p bridge-gateway accounts_route_is_read_only_and_rejects_unsupported_scope_or_quota`：1 项通过。
- 完整 workspace 测试、Windows MSVC 检查和边界检查在本轮其他 Rust 切片验证中通过；真实 Codex owner、保存账号、切换和额度仍未验收。

## Consequences

Rust 现在可以承接旧客户端的活动身份只读请求，同时明确禁止把未迁移的账号事务伪装成可用。`accounts` 最多包含当前身份的一行只读投影，管理控件必须继续隐藏；后续可在相同 owner/凭据边界下分批迁移 scan/import/switch。Python 账号运行链仍保留作为行为对照，不能由本端点声明已退役。

## Related decisions

- [Codex 活动身份快照](2026-12-19-rust-codex-account-identity-snapshot.md)
- [只读账号行映射](2026-12-19-rust-codex-readonly-account-row.md)
- [Rust Codex 守护进程环境认证读取](2026-12-19-rust-codex-verified-daemon-environment.md)
- [完整迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)
