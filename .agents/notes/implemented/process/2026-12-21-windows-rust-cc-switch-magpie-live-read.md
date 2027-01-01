# Agent Note: 授权主机 CC Switch/Magpie 只读兼容探测

Status: implemented

## Problem

Rust/Tauri 的 Codex provider 已有 CC Switch/Magpie 合成 fixture，但真实兼容性必须区分“Magpie 自身 HTTP 可读”与“Bridge/Tauri 已核验 Codex owner/provider”。用户要求继续检查授权主机 `10.17.24.100`，同时不得停止或修改真实会话。

## Decision

通过 Xterminal 使用现有连接 `杭州A10` 执行只读探测：只读取当前用户、Linux 架构、Magpie/CC Switch 进程列表、loopback Magpie `/v1/models` 响应摘要和用户目录中的 Codex control socket 路径。不上传 helper、不写配置、不连接 Codex 会话、不重启服务、不读取凭据。

## Verification

- 连接状态为 `connected`，远端为 Linux x86_64；执行用户为 `root`。
- 发现 Magpie 进程（PID `644807`）及其 bun plugin-host；未发现独立 CC Switch 进程。
- `http://127.0.0.1:3425/v1/models` 返回 HTTP 成功响应，包含 Magpie 模型字段、reasoning levels 和 service tiers；响应仅截取前 4096 字节用于探测，没有保存或修改服务数据。
- 当前 `$HOME` 下未发现 `app-server-control.sock`，因此没有把 Magpie HTTP 可读误报为 Rust/Tauri Codex owner ready。

## Alternatives considered

- **直接重启 Codex/CC Switch/Magpie 再验证** — 会改变真实用户进程和会话状态，超出只读兼容探测范围，因此拒绝。
- **把 Magpie HTTP 200 当作 Tauri owner 验收** — HTTP endpoint 不能证明 Codex app-server owner、profile 或 provider 绑定，不能替代本机 `codexPreflight`。
- **立即部署新 helper 到远端** — 当前目标只需只读兼容证据，部署会修改远端用户目录，留待用户明确确认的版本化 helper 部署验收。

## Consequences

当前证据确认授权主机上的 Magpie 服务可读，但 CC Switch 进程、Codex owner 和当前 Tauri HostId/helper 兼容仍未通过真实验收。该结果支持继续保持外部 provider 未核验时 fail closed，不启用账号切换或 Python 回退。
