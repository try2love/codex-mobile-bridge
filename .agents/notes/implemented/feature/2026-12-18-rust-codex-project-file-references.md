# Agent Note: Rust Codex 项目内文件引用

Status: implemented

本篇的项目文件引用 HTTP/Gateway 写入及 Windows 预览包验收属于早期桌面 Gateway 实现；当前 Tauri 不承载 Gateway，因此不提供该发送入口。Linux `bridge-cli` 是唯一 Gateway 服务入口，但该写入 capability 尚未声明迁入 CLI，见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。下文预览和安装事实均为历史记录。

## Problem

Rust Gateway 的 Codex 写入此前只接受文本与经服务端解析的 Skill。沿用的共享回形针 UI 能选择项目文件，但 Codex 主 composer 没有把 Rust Gateway 投影的引用能力同步到 Workbench；若直接复用通用选择器，它会请求宿主机范围，而新 Rust 接口必须拒绝该范围。Native `turn/start` 的公开协议也没有可臆造的文件附件字段。

## Decision

仅为 Windows x64、已核验的本机 Codex CLI/IDE 暴露项目内文件与目录引用能力；只在可发送的空闲状态启用。Web 主 composer 将会话 capability 同步到 Workbench，并在能力为真时显示“引用当前项目文件”；选择器隐藏任意完整路径输入、只请求 `scope=project`。其他来源、平台和缺少明确 capability 的状态不显示引用入口。

工作区 list/info 路由要求登录、本机管理上下文与本机 Codex CLI/IDE provenance，以索引保存的 cwd 作为唯一根目录。列表和元信息只返回路径、类型、名称与大小，不读取、复制或上传文件内容。服务端在发送前重新解析项目相对路径、核对绝对路径仍与选择结果一致，并拒绝越界、符号链接/reparse point、重复项、非项目 scope 和超过十项的引用。

公开路径字段使用展示形式，而非保证与操作系统 canonicalize 字符串逐字节相同。Windows 上会移除盘符路径的 `\\?\` 前缀，并将 `\\?\UNC\server\share` 转为普通 UNC `\\server\share`；内部根目录身份与访问边界仍由规范化路径及目录身份核验。

引用作为 `Operation::Send` 的一部分参与持久回执指纹，发送前按原 owner 与 cwd 再次验证。普通公开 `turn/start` 仅收到兼容旧 CLI 的 `Files mentioned by the user` 文本包装，不新增未经协议支持的附件字段；空文本加至少一个有效项目引用也可提交。发送结果未知时沿用既有回执隔离规则，不自动重放。

## 当场审计

- [显式恢复、纯文本发送与精确停止](../architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)部分扩展：显式恢复、owner 核验、idle gate 与未知写入不重放继续有效；普通附件另按[Windows 本机附件决定](2026-12-19-rust-codex-local-attachments.md)实现，不替代本篇的项目路径引用。
- [当前项目文件和目录引用](2026-10-29-project-file-references.md)部分重叠：继续复用项目根、元信息复核和不复制内容的边界；本篇只记录 Rust Gateway 与其 Web composer 的迁移切片。
- [显式宿主机文件引用](2026-12-07-host-file-references.md)属于旧通用客户端路径，本篇不继承 `scope=host`、完整路径输入或项目外引用。
- [Rust + Tauri Gateway 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)仍是全局迁移路线，本篇只实现其中 Windows 本机 Codex 项目引用的一小段；未发现应拒绝或归档的重复活跃提案。

## Alternatives considered

复用旧 `turn/start` 扩展字段并直接发送文件路径看似更结构化，但公开协议没有对应字段，不能把私有猜测写进跨进程接口。为项目引用而复制或上传文件会重复传输项目内容并扩大保存和授权范围；两者都不采用，本篇继续沿用 CLI 文本引用契约。显式用户上传普通附件属于独立能力，且另有 Windows x64 和私有存储边界，见[附件决定](2026-12-19-rust-codex-local-attachments.md)。

## Testing

Linux ext4 build copy 上通过 `cargo fmt --all -- --check` 与 `cargo test --locked -p bridge-domain -p bridge-app -p bridge-storage -p bridge-codex -p bridge-gateway`：Gateway 65 项、Codex 84 项加 1 项忽略、Application 6 项、Domain 5 项、Storage 15 项及 lifecycle 2 项通过。Node 定向回归 39 项通过，覆盖主 composer capability 透传、引用菜单 gating/文案、project scope 与工作区边界；Python Direct Codex 回归 85 项通过，确认连接失败不启动旧 fallback。完整前端套件 2,432 项通过、9 项跳过，Clippy 与 Rust 边界检查通过。Windows x64 预览包已构建并通过事务 `20261218-061926-471` 安装；7 个安装文件摘要匹配，桌面打开、Gateway 启动与本机根路由 HTTP 200 已验证。上述不代表 Windows Codex app-server owner、真实项目引用发送或完整无 Python 运行链验收。

## Consequences

该引用体验在 Windows x64 早期预览中仅对本机 CLI/IDE 会话启用；Rust App、SSH、WSL、macOS、Linux 以及其他客户端当时仍关闭该 capability。不会读取文件内容或复制内容；模型收到可解析的路径提示，但不保证模型会自动打开引用。事务 `20261218-061926-471` 是历史安装记录，当时桌面与 Gateway 可启动；当时 Codex 客户端未连接，因此没有真实 `turn/start` 或 CC Switch Gateway 兼容验收。当前 Tauri 不提供该 Gateway 写入路径，完整迁移范围见[提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)。
