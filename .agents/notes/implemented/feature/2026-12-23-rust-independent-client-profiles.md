# Agent Note: Tauri 复用独立客户端的配置登记与移除入口

Status: implemented

## Problem

原桌面“添加客户端”共用一个目录表单。Rust 只接收两类默认程序，Codex、Claude 与 DSH 的独立目录无法保存，旧客户端的登记也不会出现。把任意路径传入默认会话处理器会让名称相同的聊天混到一起，尤其是两个 CODEX_HOME 包含同一个 thread ID 的情况。

## Decision

桌面使用原版 client-profiles 表单。Rust 资料单独保存手动登记，首次写入前只读合并旧 Codex 与桌面客户端登记。保留原 family 和路径派生 ID，独立目录与默认目录、Bridge 资料及其他登记互斥。显式扫描只检查用户目录与当前 Codex 目录的同级候选。读取独立 Codex 历史时按登记 ID 复核目录对象，分页游标与入口关联。移除必须确认，只取消本机登记。

`client-profiles.json` 在配置写锁中重新读取和校验，按版本 1 原子替换。Codex 和其他独立桌面入口各自最多 16 条。空登记表也要保存，避免移除最后一条后重新导入旧记录。Linux 保留已有 Claude 登记，新增 Claude 桌面配置只在 Windows 与 macOS 开放。

Windows 比较前规范化长短路径，旧版卷标识与目录索引按完整宽度核验，避免 Python 3.12 的记录被错误拒绝。Codex 显式设置的 `sqlite_home` 必须指向所选目录。账号、模型和额度读取都按入口选取运行时，仍由原生控制端点核验 owner。独立目录缺失或被替换时请求失败。

## 关联决策

[独立客户端](../../implemented/architecture/2026-11-05-independent-client-instances.md)负责原生目录和移除语义，[独立 Codex](../../implemented/feature/2026-11-01-independent-codex-home.md)负责索引隔离。[默认程序](2026-12-23-rust-windows-default-applications.md)与本篇共用表单，默认程序和独立目录各有登记类型。[手动登记 WSL](../../implemented/feature/2026-11-11-manual-wsl-client-registration.md)使用发行版身份，保持独立。原生发送与附件笔记处理已有会话的写入，不授予目录登记任何写入权限。

## Alternatives considered

沿用旧文件可以让两个版本同时看到新增记录，但两个版本的启用状态和锁范围不同，会互相覆盖。仅保存路径更简单，却无法察觉同一路径的目录被替换。完全重新生成入口 ID 便于区分新旧客户端，会丢失与已有本机记录的对应关系。

## Consequences

读写都需要重新核验目录。显式扫描只取每个父目录下至多 256 个匹配名称的候选，配置文件读取上限为 1 MiB。文件检查交给阻塞线程。旧登记损坏时，客户端列表保留可用的默认安装项并提示独立配置异常，保存拒绝覆盖损坏数据。登记状态与原生会话写入权限分别处理。

## Verification

Windows 和 Linux 的 `bridge-desktop` 回归覆盖默认路径冲突、旧登记导入、配置错误、锁冲突、确认移除与目录替换。两份临时索引包含相同会话 ID，`independent_codex_history_stays_with_the_selected_registration` 检查列表、分页、跨入口游标拒绝及目录身份变化。真实账号和模型读取还需要运行中的 Codex owner。
