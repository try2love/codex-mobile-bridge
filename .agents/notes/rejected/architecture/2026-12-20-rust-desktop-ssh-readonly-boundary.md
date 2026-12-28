# Agent Note: Windows Tauri SSH 只读接入边界审计

Status: rejected — 用户明确要求继续推进 Windows Tauri 的受管 SSH helper 只读接入

## Problem

Windows Tauri 当时只读取 Codex 已登记的 SSH HostId、alias 和显示名称，不连接主机、不启动 `bridge-remote`、不读取远端会话。直接接入旧 Gateway 会重新绑定 HTTP 生命周期；浏览器任意提交 alias、路径、命令或 helper 路径会破坏主机身份边界。

## Proposal

本篇原提议保留 `codexRemoteHosts(null)`，暂不在 Windows Tauri 接入 SSH helper。远端读取应等待 helper 发布、缓存、目标账号隔离和 Windows/WSL/SSH 验收契约完成；在等待期间不新增 `codexRemoteSessions` 或 `codexRemoteHistory`。

此提议已被用户要求 Windows 优先继续 SSH/Codex 迁移取代。当前受管 HostId + 严格 SSH transport + 用户确认部署决定见[已实施的 Tauri SSH helper 读取架构](../../implemented/architecture/2026-12-21-tauri-managed-ssh-helper.md)。本篇保留的安全约束仍有效：不接受客户端 alias、任意命令、路径或凭据；禁止直接拼接 SSH 命令和 Python fallback；HostId 必须从当前受信 Codex home 重新解析，严格验证 SSH host key，并关闭无关转发能力。

## Alternatives considered

- 由 Linux `bridge-cli` Gateway 承载 SSH 只读路由，可以避免 Tauri transport，但会让 Windows 桌面重新依赖常驻 Gateway，与“关闭桌面即退出”边界冲突。
- 让桌面增加版本化 helper 适配器可保留本机桌面生命周期，但需要包内 artifact 摘要校验、明确首次部署/升级确认和真实平台验收；用户选择了受管 HostId 路由和显式确认这一方案。
- Tauri 直接运行任意 alias/命令可减少 crate，但绕过 typed helper 和 HostId allowlist，因此拒绝。

## Acceptance criteria

- 当前实现不依赖 `bridge-gateway`、Axum、Bridge HTTP listener、命名管道或 Unix socket；Linux `bridge-cli` 仍是唯一后台 Gateway 服务入口。
- 仅通过 HostId 接入远端 Codex 只读列表/历史/observe；首次部署或升级 helper 需要用户确认且不使用 Python、sudo 或常驻服务。
- 缺少 helper、HostId 不存在、SSH host key 未受信或摘要不匹配时失败关闭；绝不回退到本机同 UUID 会话。

## Risks

helper 首次部署和升级仍需要可见确认；内容 SHA-256 能检查完整性，但不能单独证明发布者身份。当前首轮 helper 仅支持 Linux x64，远端读写、WSL、多架构和真实目标主机验收仍按现行 Note 单独追踪。
