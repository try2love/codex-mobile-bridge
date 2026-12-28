# Agent Note: Rust ZCode Relay owner 代次防护

Status: implemented

## Problem

官方远控的 Relay provider 尚未迁入 Rust。后续传输若只保存当前设备 SID，旧 Relay 断线或被 KICKED 后的迟到事件就可能误伤新连接，旧会话 owner 也可能被继续当作当前身份使用。直接把完整登录、HTTP、WebSocket 和跨平台凭据实现混入本切片，会把尚未验证的远端实现细节伪装成 Rust 已接管能力。

## Decision

`bridge-zcode` 提供纯 Rust `RelayOwnerGuard`，作为未来 provider 的连接所有权状态边界。`begin_attempt` 先核对官方链接 MID 与调用方给出的本机 MID，再分配当前 guard 实例内单调递增的 `RelayEpoch`，同时撤销先前 owner。`bind` 仅接受同一活动代次的证据，要求设备 SID/MID 与链接精确一致、Relay 认证 SID 一致、配对状态为 `Matched`，且 terminal SID、窗口会话 ID 与 bridge connection ID 非空且无边界空白；成功后返回字段不可外部改写的 `VerifiedRelayOwner`。

调用方以 `is_current` 核验完整 owner，而非仅比较 SID。`terminate` 只清除指定的活动代次；KICKED、断线与超时均清除 owner 和待完成尝试，不会自动重连或复活。迟到的旧代次终止事件不清除新 owner，重复终止返回 `false`。代次只在当前 guard 实例内有效，不持久化、不代表远端票据或服务端身份已被验证。

该实现不执行 HTTP/WebSocket、登录、ticket 获取、超时调度或 request ID 校验，不解析 workspace，也不接入 Tauri；合成测试只验证传入证据的本地状态转换。未来 transport 必须在此 guard 之外取得实际协议证据，且不得把合成测试当作真实账号或官方 Relay 验收。[Rust/Tauri 官方远控提案](../../proposed/architecture/2026-12-21-rust-tauri-zcode-official-remote.md)仍保留完整迁移范围与验收标准；既有实验中的 SID/MID、owner epoch、KICKED 和未知写入不重放约束见[官方远控实验](../feature/2026-11-04-zcode-official-remote-experiment.md)。链接输入与本机 MID 的先行 Rust 边界见[链接身份校验](../feature/2026-12-21-rust-tauri-zcode-link-validation.md)及[本机 MID 受信读取](../feature/2026-12-21-rust-tauri-zcode-local-mid-reader.md)。

## Alternatives considered

- **现在实现完整官方 Relay transport** — 能更快形成端到端可见能力，但会同时引入尚未完成的平台登录、安全存储、网络与窗口 owner 验收；这次只实现不依赖这些前提的本地状态围栏。
- **继续只维护链接 parser** — 可避免建模 provider 状态，但不能给后续 Rust transport 提供 owner 代次失效规则，因此增加独立、无网络副作用的 guard。

## Consequences

Rust 后续 Relay 实现有可直接复用的 owner 与代次状态类型，合成测试能证明 stale owner、旧 KICKED 事件和终止后复活都被拒绝。该 crate 目前没有任何官方 Relay 调用者，旧 Electron/Python consumer 未改变，ZCode 官方远控仍未迁移完成；传输实现仍须另外证明设备列表唯一性、fresh ticket、request/bootstrap/workspace 身份及跨平台凭据安全。

## Verification

- `cargo test --locked -p bridge-zcode` 覆盖精确 MID/SID、Relay 认证 SID、pair 状态、连接代次切换、stale attempt、KICKED、断线、超时及旧 KICKED 不影响新 owner。
- 没有访问官方服务、真实账号、Relay、客户端进程或旧 Python/Electron consumer。
