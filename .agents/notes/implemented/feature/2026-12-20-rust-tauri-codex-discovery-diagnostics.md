# Agent Note: Rust Tauri 本机 Codex 会话发现诊断

Status: implemented

## 问题

Rust/Tauri 桌面已经不再承载 Bridge Gateway；会话列表和历史直接读取选定的本机 Codex home。迁移期间仍需要区分索引缺列、归档状态、来源识别和 rollout 不可读等情况，否则桌面只能显示“没有会话”而无法判断资料是否损坏。

## 决定

- `bridge-desktop` 新增只读 `codexDiagnostics` 命令，复用 `bridge-codex::discovery_diagnostics`。
- `null` 请求返回选定 Codex home 的总体计数、索引 schema 和来源；可选 `thread` 只接受 UUID，用于返回该会话的来源、归档状态和 rollout 可读性。
- 命令只使用 Tauri 进程已有的 Codex home 配置，不接受浏览器提交的路径、数据库文件或其他字段；空 UUID、未知字段和非法 UUID 均失败关闭。
- 该命令不启动 Codex、不恢复会话、不建立 Bridge Gateway、HTTP listener、命名管道或 Unix 套接字，也不返回凭据或 rollout 正文。

## 后果与边界

- Rust 单元测试覆盖总体诊断、单会话目标诊断以及伪造路径/未知字段/非法 UUID 拒绝。
- `rust/desktop/adapter.js` 暴露 `bridgeDesktop.codexDiagnostics`，因此 Tauri 页面可以按需读取该诊断；现有页面未自动触发，避免后台扫描和隐私泄露。
- 真实 Codex home、CC Switch/Magpie profile 与跨平台文件权限仍需在对应平台人工验收；合成 fixture 不替代这些验收。

## 备选方案

- 继续依赖旧 Python `/api/sessions/diagnostics`：放弃，因为桌面已移除 Python 运行时和 Bridge Gateway。
- 在窗口启动时自动扫描并缓存诊断：放弃，因为会增加启动 I/O，并可能在未请求时暴露本机会话来源信息。
