# Agent Note: Tauri Codex 项目引用发送契约

Status: implemented

## Problem

工作区 provider 已经能够列出和核验项目内文件，但 Tauri `codexSessionSend` 仍把所有引用丢弃，导致页面即使保留引用元数据也不会进入原生 Codex 写入回执。若让页面提交 `root`、`cwd` 或任意绝对路径，会重新打开跨会话文件访问边界。

## Decision

`CodexSessionSendRequest` 只新增严格的 `references` 数组，复用 `bridge-providers::workspace::ReferenceInput` 的 `path`、`absolutePath` 和 `scope` 字段。桌面命令不接受根目录、cwd 或其他浏览器选定的工作区字段；发送前先取得已恢复 live session 的 owner，确认 `owner.thread.thread_id` 与请求 thread 一致，再从 owner 的唯一 `thread.cwd` 派生项目根目录。

非空引用在有界 Tokio blocking 任务中调用 provider 的 `resolve_references`，重新核验项目相对路径、展示绝对路径、目录身份、符号链接/reparse、scope、重复项和最多十项限制。校验失败在 `submit` 预约持久回执之前返回；空数组不读取文件。成功结果作为 `Operation::Send.references` 参与现有排序、owner 核验、回执指纹和未知结果不重放语义。

桌面仍是本机 Tauri 命令宿主，不启动 Bridge Gateway、不创建命名管道或 Unix 套接字。overview mini composer 通过 Tauri `workspaceList`/`workspaceInfo` 提供项目相对路径选择器，只维护 `path`、`absolutePath` 和 `scope=project`；不提供完整路径输入、root/cwd、preview 或 download。异步选择结果绑定当前 thread 和 live generation，旧会话结果会被丢弃。

## Alternatives considered

复制旧 Python `Manager` 的文件附件逻辑会把路径解析、会话所有权和回执耦合在桌面类中，拒绝。接受页面提交的绝对根目录会允许读取当前 Codex owner 之外的文件，拒绝。把文件内容上传或新增未公开的 `turn/start` 字段会改变原生协议和保存边界，拒绝；继续发送结构化引用生成的已有文本提示。

## Testing

- `bridge-providers::workspace` 保留并覆盖项目相对路径、绝对路径二次核验、遍历、符号链接/reparse、重复和十项上限。
- `bridge-desktop` 覆盖严格未知字段、合法引用进入 `Operation::Send.references`、绝对路径/遍历、变更绝对路径、重复、超过十项和符号链接拒绝。
- `bridge-application` 与 `bridge-storage` 的既有测试继续验证引用绑定到回执操作及其指纹；未知结果保持待确认且不自动重放。
- Tauri overview 合同测试 `11` 项通过，覆盖相对 `workspaceList`、文件/目录选择、重复与第 11 项拒绝、空文本引用发送、未知结果清空和 generation 失效；两份 JS/CSS/i18n 资源保持同步。
- Windows 预览构建与原位安装事务 `.local/windows-preview/20261220-152824-637/record.json` 通过；安装版关闭后进程退出，重开 PID `52200`，Bridge 自身 TCP listener 为 `0`。

## Consequences

Tauri 发送链路不再静默丢弃已选择的项目引用，且不会因为页面参数而扩大文件访问根目录。该选择器仅适用于本机 CLI/IDE 会话；SSH/WSL/远端工作区和 Linux CLI 的对应发送入口仍未在本切片中迁移，Python 客户端运行链也尚未整体退役。

## Related decisions

- [Tauri 本机工作区命令](2026-12-20-rust-tauri-local-workspace-commands.md)
- [Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)
- [Rust Codex 项目内文件引用](2026-12-18-rust-codex-project-file-references.md)
- [完整 Rust + Tauri 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)
