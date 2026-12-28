# Agent Note: Rust Gateway 移动更新运行链

Status: implemented

## Problem

`rust/providers/src/updates.rs` 已经能够核验固定 GitHub 仓库的发布版本、Android 资产名称、大小和 SHA-256，但 Rust Gateway 仍没有接入原版 `/api/mobile/update` 的检查、准备、状态和安装包下载路径。旧 Python 服务还承担下载缓存、有限重定向、Range 传输和失败重试，直接删除它会让原版移动端更新入口失效。

## Decision

更新服务直接持有 Gateway 取消令牌。工作线程启动后即可检查版本，Gateway 关闭时中断下载并由任务清理暂存文件。原先的异步初始化任务在首次调度时就设置了关闭标记，导致版本查询只在调度前的短暂窗口可用。缓存下载回归先让出执行权，再核对运行与关闭状态。

Linux `bridge-cli` Gateway 现在承载经过认证的 `/api/mobile/update`、`/api/mobile/update/prepare`、`/api/mobile/update/status/{id}` 和 `/api/mobile/update/packages/{id}`。服务复用 provider 的固定仓库 `Catalog` 和 Android `Package` 身份，客户端提交的版本、大小、摘要必须与当前目录中的已核验发布完全相同。发布元数据使用固定 GitHub API 地址并限制 4 MiB，安装包限制 512 MiB；下载只允许 GitHub 官方发布域名的 HTTPS 重定向，拒绝凭据、非标准端口和其它主机。

下载任务保存在 Gateway 资料目录的 `mobile-updates/` 内存任务表和私有缓存中。任务最多保留两个，任意时刻只运行一个下载，重复准备同一发布返回同一任务。临时文件以独占创建、写入后 flush/sync、摘要与大小核验后原子改名为 APK；缓存状态保留 24 小时，失败任务在临时文件清理后才能重试。安装包响应沿用旧的 SHA-256 ETag、单 Range、If-Range、206/416 和 Android MIME/文件名合同，响应流持有 reader 计数，避免清理正在传输的缓存。

认证、来源、CSRF 和 IP 访问规则继续由 Gateway 现有中间件执行。Windows Tauri 桌面不启动 `RunningGateway`，不监听 HTTP，因此不会通过这组路由获得更新服务或网络能力。`/api/updates` 的会话失效订阅仍是另一条协议，不被用来承载移动版本下载。

本次只迁移移动更新的检查、下载准备、状态和 APK 传输核心。`/api/mobile/events`、`/api/mobile/events/read`、发布提醒快照和通知生产者仍由旧 Python 消费者使用，旧模块在所有消费者切换并验证前继续保留；这组未迁移能力不能被本笔记的下载验证结果代称为已完成。

本次同步审计了[移动版本提醒决定](../feature/2026-12-09-android-update-notifications.md)、[Rust/Python 残留审计](2026-12-24-rust-python-residual-audit.md)和[Linux Rust Gateway 说明](../../../../docs/linux-rust.md)。移动版本提醒决定继续约束事件游标、已读状态和平台筛选，后续迁移需保持其独立通知语义。

## Alternatives considered

### 继续把移动更新保留在 Python Gateway

这样可以复用完整的公告线程和通知管理器，但 Linux CLI 的更新下载仍依赖 Python 运行时，不能完成当前 Rust 运行链迁移。旧 Python 模块仍因事件和公告消费者而保留，下载核心先迁入 Rust，不用它作为新的下载入口。

### 复用 `/api/updates` 会话订阅协议承载移动更新

该协议只传送已认证桌面会话的 list/session/display 失效索引，既没有发布元数据、下载缓存，也没有 Range 传输契约。混入移动安装包会扩大通用订阅的权限和生命周期，因此保持两个协议分离。

### 接受客户端提交的下载 URL

可减少发布目录解析，但会重新引入任意外部下载和网关凭据泄露边界。固定仓库、资产名称和重定向主机白名单同时核验发布身份与传输来源，因此不采用。

### 让 Windows Tauri 内嵌 Gateway 提供移动更新

这会恢复桌面 listener、服务生命周期和 HTTP 暴露，违背桌面只作本机命令宿主的既有决定。Windows 更新能力仍须走 Tauri 自身的候选安装链，不通过本机 Gateway。

## Consequences

Linux CLI 的 Android 更新检查和下载已经不再依赖 Python，原版页面和移动端可以继续使用相同的 URL、JSON 状态和 Range 下载语义。缓存与并发限制、摘要验证、重定向白名单和认证边界在 Rust 侧集中执行，失败时保持 fail closed。

已认证的[手机事件收件箱](2026-12-24-rust-mobile-events-runtime.md)在 appUpdates=1 时读取对应平台的公告快照。独立定时刷新、iOS/HarmonyOS 系统级提醒和旧网关消费者迁移仍待完成。

## Verification

- `cargo check --locked --offline -p bridge-gateway --all-targets` 通过。
- `cargo test --locked --offline --workspace` 通过，1098 项通过、6 项忽略。
- `mobile_updates` 单测通过，覆盖重定向白名单、单 Range/If-Range 选择、缓存 APK 响应和 reader lease；API 回归通过，覆盖未登录拒绝、无效版本、无效任务标识和无效准备正文。
- `cargo clippy --offline -p bridge-gateway --lib --no-deps -- -D warnings` 通过。
- `cargo check --locked --offline -p bridge-gateway --target x86_64-pc-windows-msvc --lib` 通过，确认 Windows 目标可编译；没有把这次本机编译当成真实 GitHub Windows runner 或移动端真机验收。
