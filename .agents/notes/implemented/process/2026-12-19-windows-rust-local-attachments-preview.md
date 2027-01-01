# Agent Note: Windows Rust 附件预览原位更新

Status: implemented

## Problem

Rust Gateway 的本机 Codex 文件上传链已经完成源码回归，但已安装的 Windows x64 预览包尚未包含这些改动。只验证编译或另存 ZIP 不能证明用户安装目录运行的是该代码。

## Decision

使用 `scripts/package-rust-windows.ps1` 从当前工作树构建 Windows x64 包，验证 ZIP SHA-256 为 `990f9fb997a3ed04d75fdace854c47b6592e414542bf16c0e8df080ded6b356e`，解包到新的 `.tmp/windows-rust-attachment-preview-bb38e6d0495d408bb3b9259557b32c38`，再通过事务安装器原位替换预览。安装前只停止安装目录中已核验的 Rust `Codex Mobile Bridge.exe` 与 `bridge-gatewayd.exe`；未停止 Codex App/CLI、Python Desktop adapter 或触碰真实会话。安装后逐文件核对 7 个 payload 的 SHA-256，并重新启动桌面及 Gateway。

## 当场审计

- [Rust Codex 本机附件](../feature/2026-12-19-rust-codex-local-attachments.md)记录功能和安全边界；本篇只记录实际包、安装事务与启动结果。
- [Windows Rust 文本预览安装](2026-12-18-windows-rust-workspace-preview-update.md)记录前一事务；本次生成独立新事务，不覆盖旧事务回滚备份。
- [Windows 预览事务恢复](2026-12-18-windows-preview-transaction-recovery.md)继续约束失败时的恢复方式；本次事务状态为 `installed`，无需恢复。
- [CC Switch/Magpie 兼容 smoke](2026-12-17-windows-codex-catalog-compat-smoke.md)与[v4 Magpie helper smoke](2026-12-18-rust-helper-v4-magpie-catalog-smoke.md)仍区分合成 fixture、helper 直连和已登录 Windows Gateway 端到端测试。

## Alternatives considered

只生成新 ZIP 不改安装可避免短暂停止预览，但不能满足用户要求观察本机已安装 Windows 版本。使用第二安装目录可保留旧进程，却会切换资料目录和入口，也不能验证原位替换，因此沿用已有可回滚安装事务。

## Consequences

- 收益：原安装目录运行当前 Rust/Tauri 预览，安装记录、旧版备份、包来源和 7 个 payload 摘要均可复核。
- 代价与已知上限：替换短暂停止 Bridge 自身；Rust 预览仍使用独立资料目录，不导入旧账户、设备绑定或 Python 配置。
- 验收上限：新 Gateway 根路由和匿名 `/api/auth` 返回 HTTP 200，响应状态为 `authStatus=anonymous` 且 `authenticated=false`。没有已认证请求，未调用 `config/read` 或 `model/list`，因此 CC Switch/Magpie Windows Gateway 端到端兼容仍未验收。未连接或写入真实 Codex 会话。

## Verification

事务 `.local/windows-preview/20261219-022420-936/record.json` 的状态为 `installed`，包版本 `0.1.0`，7/7 文件与记录摘要匹配。安装后进程为 `Codex Mobile Bridge.exe` PID `20116` 与 `bridge-gatewayd.exe` PID `38856`，镜像都位于已安装目录；桌面显示“网关运行中”，匿名 `GET http://127.0.0.1:8787/api/auth` 返回 HTTP 200。匿名 `GET /attachments.js` 与 `GET /app.js` 也返回 HTTP 200，附件脚本包含 `uploadPending`，应用脚本包含 capability 透传字段。Rust 三 crate Linux ext4 Clippy 与测试、Windows 文件句柄和上传存储定向测试、附件 UI 与笔记门禁另见[附件实现记录](../feature/2026-12-19-rust-codex-local-attachments.md)。
