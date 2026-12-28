# Agent Note: Rust/Tauri Codex owner 只读预检

Status: implemented

## Problem

Tauri 的 `codexCatalog` 过去直接调用模型目录读取器。没有已运行的 Codex app-server、控制端点身份无法核验或平台无法提供 owner 证明时，调用方只能得到混合的异常，无法区分“尚未运行”和“身份未知”，也没有一个稳定的 fail-closed 状态给 UI。目录读取若遇到这些情况不得启动 daemon、回退 Python 或把未知运行时当成可用。

## Decision

新增 `codexPreflight` 本机只读 action。它只使用 Rust `LocalRuntime::discover` 和 `connect_existing`，不接受 renderer 路径/provider 参数，不启动进程、不写配置、不连接 Bridge Gateway。结果固定为：

- `ready`：现有 app-server 连接成功且返回的 `ConnectedRuntime.owner` 已核验；连接随后立即关闭。
- `blocked`：Codex 数据目录/原生运行时不可用，或控制端点不存在；这表示当前没有可读取的现有 runtime。
- `unknown`：端点连接或 owner 身份核验失败，或当前平台无法提供 owner 证明；不允许把该状态提升为 ready。

`codexCatalog` 先执行同一预检。非 `ready` 时返回空模型数组、`status`、`ownerVerified:false` 和不含路径/凭据的通用 `modelError`，不进入目录读取；`ready` 时继续调用既有 owner-aware catalog reader，并在响应中标记 `status:"ready"` 与 `ownerVerified:true`。原有模型目录字段保持兼容。

## Alternatives considered

- **继续直接调用模型目录并暴露原始异常** — UI 无法区分阻塞和未知 owner，且容易把可读性误判为身份可信，因此拒绝。
- **预检失败时自动启动 Codex daemon** — 会改变用户进程生命周期并绕过“只读观察”边界，因此拒绝。
- **让 renderer 提供 Codex home/provider** — 重新引入浏览器选择路径和跨 profile 混读风险，因此拒绝。
- **回退旧 Python Gateway 或 Electron holder** — 违反 Rust runtime purity 和桌面无 Gateway 约束，因此拒绝。

## Consequences

Windows x64 在 Codex owner 正常运行时有明确的 ready gate；未运行、身份变化或未支持的平台会保持 blocked/unknown，目录响应不会伪造模型或 owner。该切片只覆盖本机 Codex 只读模型目录的 admission 状态，不实现账号切换、写操作、SSH/WSL 远端 owner 或真实 CC Switch/Magpie 现场验收。

## Verification

- `cargo test --offline -p bridge-desktop codex_preflight`：通过，覆盖缺失 Codex runtime 的 blocked 状态、空目录响应、无 Gateway 日志和无 Python fallback。
- `cargo clippy --offline -p bridge-desktop --all-targets -- -D warnings`：通过；`cargo fmt --all -- --check`：通过。
- 未停止或连接真实 Codex 会话，未修改账号、CC Switch、Magpie 或 SSH/WSL 配置；ready 状态仍需在 Codex app-server owner 正常运行的 Windows 机器上现场验证。
