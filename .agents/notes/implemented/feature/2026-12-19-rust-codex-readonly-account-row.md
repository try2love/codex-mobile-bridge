# Agent Note: Rust Codex 只读账号行映射

Status: implemented

## Problem

Rust `GET /api/accounts` 已经能够读取经过 `bridge-codex` 脱敏的活动身份，但仍返回空 `accounts` 列表。这样外部 profile（尤其 CC Switch/Magpie）无法获得一个稳定的当前接入标识，也容易让消费者误以为账号列表读取失败。直接复用 Python 保存账号记录会重新引入凭据、额度、切换和导入边界。

## Decision

Linux `bridge-cli` Gateway 只把当前 `CodexIdentitySnapshot` 映射为至多一个只读 account row。row 只含稳定摘要 ID、显示名称、`kind`、当前 `profile`、`provider`、`model`，原生 ChatGPT 额外含已脱敏 `email` 和 `planType`，并标记 `readOnly:true`。CC Switch/Magpie 保持 `kind:"external"`，不探测或改写其配置。Tauri 桌面不承载该 HTTP route，使用独立的只读本机命令。

ID 使用版本化 SHA-256 摘要，输入包括身份类型、profile、provider。原生 ChatGPT 另绑定 email（缺失时用显示名）和当前工作区指纹。指纹来自 `account/read` 的 `workspaceRouting.chatgptAccountId`、路由策略和服务提供的 `userId`。相同邮箱可以属于多个工作区，单用邮箱会把上一个工作区的额度显示给下一个工作区。原生标识和指纹都留在 Rust 进程内。切换模型保留行 ID，刷新详情缓存键。切换工作区、用户或路由策略同时更换两者。

`signedOut` 只返回当前状态，不伪造 account row 或 `activeId`。envelope 固定 `readOnlySnapshot:true`、`canSwitch:false`、`canManageDesktop:false`，拒绝账号切换、非 desktop 入口与凭据字段。公开预测和铃铛见[重置动态](2026-12-29-rust-account-reset-outlook.md)。

## Existing decisions reviewed

- [Rust Codex 活动身份只读快照](2026-12-19-rust-codex-account-identity-snapshot.md)：继续只信任 app-server 的当前活动 profile，不读取保存账号或凭据文件。
- [Rust Codex 只读账号活动身份端点](2026-12-19-rust-codex-readonly-accounts-route.md)：保留 Linux CLI Gateway 的 HTTP 认证、desktop scope 和 quota fail-closed 边界；本篇仅把空列表扩展为单行投影。Tauri 账号 UI 现走本机命令，见[当前桌面命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)。
- [Rust 原生目录只读兼容 CC Switch 与 Magpie](../architecture/2026-12-17-rust-codex-native-model-catalog.md)：外部 provider 的配置所有权仍在 CC Switch/Magpie，账号行只展示当前 profile/provider/model。
- [Tauri Gateway 总体迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：账号 CRUD、导入、切换和额度仍是后续独立切片，不在本切片恢复。

## Alternatives considered

继续返回 `accounts:[]` 最保守，但会丢失稳定的当前接入标识并让外部 profile 无法对齐。复制 Python `Accounts.public()` 会携带保存账号、`baseUrl`、额度和管理状态，扩大远程网页可见面并延续 Python 运行时，拒绝。使用原始 Codex account ID 或 API key 作为 row ID 会泄露身份材料且无法覆盖外部 profile，改用版本化非机密摘要。

## Consequences

兼容消费者现在可以把当前活动身份视为一个明确的只读行，并在 model 切换后继续使用相同 ID；CC Switch/Magpie profile 名称、provider 和 Unicode model 保持可见。任何账号切换、导入、保存凭据或 desktop 管理仍明确不可用，且签出状态不会留下伪造活动账号。摘要 ID 不是远程账户证明，也不代表真实 provider 或 Windows 实机兼容验收。

## Testing

- `bridge-gateway` 单测覆盖外部 profile 单行投影、ChatGPT 字段白名单与 secret/base URL/quota 排除、model 变更 ID 稳定、signed-out 空行和非法文本失败关闭。
- Gateway API 测试确认 `entry=ssh`、无效的 `resetForecast` 和 `POST /api/accounts`（包含切换/凭据样例）均拒绝。
- 合成 fixture 不读取真实 Codex 账号、CC Switch/Magpie 配置或用户会话；Windows 已安装版本的真实 provider 验收仍需单独记录。

## Related files

- `rust/gateway/src/accounts.rs`
- `rust/gateway/src/api.rs`
