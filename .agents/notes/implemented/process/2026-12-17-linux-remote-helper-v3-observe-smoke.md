# Agent Note: Linux x64 远端助手 v3 Observe 烟测

Status: implemented

本篇保存的是 2026-12-17 helper 直连 smoke 及当时尚计划的 Windows Tauri Gateway HTTP 验收路径。该预览路径已不适用于当前桌面；Tauri 不运行 Gateway，Linux `bridge-cli` 是唯一服务入口，见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。以下远端 helper 只读结果仍是历史现场证据，不扩大为当前产品路由。

## Problem

版本 3 helper 已加入类型化 `Observe` 请求，但此前只有 fake stdio/Gateway 测试和版本 2 的真实列表、历史、模型目录 smoke。需要在用户授权的 Linux x64 主机上确认新 helper 能读取真实会话的只读状态，同时证明它不把远端主机伪装成可写 owner。

## Decision

使用当前 Windows 预览包同源的 `bridge-remote` Linux x64 binary（SHA-256 `327be38fcae9717e372d9cb84fdc613fc50240acedadf6ffa3c9ebe82f588a59`，版本 `0.1.0`），通过已核验 OpenSSH 主机 `10.17.24.100` 的 `root` 登录配置临时放入目标用户私有缓存：

`/root/.cache/codex-mobile-bridge/0.1.0-327be38fcae9717e372d9cb84fdc613fc50240acedadf6ffa3c9ebe82f588a59/`

测试只发送版本 3 的 `Hello`、`List` 和 `Observe` 帧。List 返回 100 条会话；选择第一条 thread `01a25e38-d54b-7de0-bdea-620598c230b2` 后，Observe 返回：

- `loaded=true`
- `threadId=01a25e38-d54b-7de0-bdea-620598c230b2`
- `source=desktop`
- `provider=magpie`
- `cwd=/root/BioCVRCS/ZLMediaKit`
- `status=active`
- `ownerVerified=false`
- 未返回 `proxyGeneration`

请求没有 `thread/resume`、`turn/start`、审批、停止或其他写 RPC；Observe 只读取 loaded/list 和不含 turns 的 thread/read 元数据。测试结束后删除远端 helper、游标密钥和空缓存目录，并确认目标缓存路径不存在；本地协议脚本也删除。Codex home 未被写入测试 helper 缓存。

## Existing decisions reviewed

- [Rust Codex 被动运行时观察](../architecture/2026-12-16-rust-codex-passive-observation.md)：继续要求只读观察不启动/恢复线程，并以来源、provider、cwd 校验线程身份。
- [Rust SSH 只读 Gateway 路由](../architecture/2026-12-17-rust-ssh-readonly-gateway.md)：保持 HostId allowlist、严格 host key、失败不回退本机；本 smoke 只验证 helper 直连，不替代 Gateway HTTP。
- [Codex v3 Observe 与旧直连退役](../simplification/2026-12-17-codex-direct-connection-retire-legacy-fallback.md)：远端 `ownerVerified=false` 不得升级为写控制授权。

## Alternatives considered

直接调用目标 Codex 的写接口可以更快验证状态，但会改变真实会话并违反只读验收边界，因此不采用。仅在合成 home 上运行 v3 helper 能验证帧编码却不能证明真实 Codex 索引、来源和状态可读，因此不足以替代本次主机 smoke。当时通过已安装 Tauri Gateway HTTP 发送 Observe 原可覆盖更多层，但当前桌面已不运行 Gateway，该路径已由[Tauri 桌面命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)取代；Linux CLI 的 helper 路由仍需单独接线与验收。

## Consequences

真实 Linux x64 目标确认 v3 helper 可读取一条正在运行的 Desktop/Magpie 会话的白名单状态，并正确保持不可写 owner。结果证明 helper 与目标 Codex home/app-server 只读协议兼容，不证明 Windows Tauri 登录、HostId Gateway 路由、远端 SSE、首次部署/升级或任何远端写控制已经完成。临时 helper/cache 已清理，后续 smoke 需重新部署与核验摘要。
