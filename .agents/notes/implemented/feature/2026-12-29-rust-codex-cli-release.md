# Agent Note: 在原版连接管理中释放本机 Codex 订阅

Status: implemented

## Problem

原版会话菜单和设置调用 `/api/cli-connections`。Rust 网关接管本机 CLI 会话后，关闭页面仍保留订阅，原生执行者可能持续占用。关闭共享服务还会影响同目录的其他聊天。Windows 命令宿主与网关需要复用同一套按连接释放的规则。

## Decision

只列出当前宿主显式加入的本机 Codex CLI 和 IDE。每笔新订阅有独立随机标识。用户按标识提交等待、停止并释放或只读核对。等待期间允许原任务完成，退出面板后等待继续。停止前核验原连接、回合、目标和后台任务。先写 SQLite 回执，再向同一连接发送一次 `thread/unsubscribe`。读回 `notLoaded` 才标为已释放。核对只用保存的原执行者摘要和线程读取原生状态。

网关可让多个登录查看同一条在线会话，释放权属于首次显式接入的登录。原登录有效时，其他登录的重连复用会话，但拿不到释放标识。原登录失效后，下一次显式重连才把释放权交给新登录，同时签发新标识。回执按登录与本机配置隔离。Windows 桌面沿用本机资料和账号写锁。

### 当场审计

[所选连接与有界核对](../../implemented/bug-fix/2026-11-30-cli-selected-release-and-bounded-checks.md)和[等待升级](../../implemented/bug-fix/2026-11-10-cli-release-and-safe-recovery.md)约束原面板与回执。[主动释放](../../implemented/feature/2026-11-01-cli-connection-release.md)的原生延迟卸载语义适用于当前协议。[整服务维护](../../implemented/feature/2026-11-11-cli-scope-writer-release.md)、[强制退出](../../implemented/feature/2026-11-11-cli-explicit-force.md)及其他客户端的原生进程操作有独立授权。本次订阅来源是[显式恢复](../../implemented/bug-fix/2026-12-29-codex-loaded-thread-subscription.md)。

## Alternatives considered

按线程 ID 查找当前连接能复用菜单已有参数，但迟到的释放会误伤刚建立的新订阅。直接关闭代理省去一次请求，却无法得到原服务的退订确认。仅在内存保存结果能减少磁盘写入，但重启后无法辨别已经提交的请求。

用配置目录作为回执和连接的唯一范围能沿用共享会话表，但在两个独立登录的实测中，第二个登录可以列出第一个登录持有的连接。使用输入建议的登录登记能减少状态字段，却会让可选的采样能力决定能否释放连接。

## Testing

Windows x64 通过 `isolated_task_continuation` 核对 Tauri 的列表、等待、停止、核对、重复回执和继续任务。Debian x64 的独立 CLI 网关使用 Codex 0.180.0、隔离配置和回环模型服务。另一登录最初可见一个连接。修正后，第二个登录在查看、重连、等待、退订和原登录注销后均读到空列表与空回执。显式重连交接后，旧标识和前一登录的核对请求被拒绝。原服务分别确认退订和仍加载，两次结果均为 `detached`。并发重复提交、错误 CSRF、旧任务和空闲释放均已核对。

原版菜单和设置沿用 `/api/cli-connections`。退役的[网络恢复面板](2026-11-11-cli-network-recovery-panel.md)曾在合并上游后重新出现。Windows Chromium 与 WebKit 的宽窄页面以合成回执核对显式继续、切换到连接管理、确认前没有写入、最终只释放所选连接，见 `.tmp/rust-release-validation/q13-join-cache.log`。

## Consequences

一条订阅可以独立释放，共享原生服务继续持有其他任务。等待期间每两秒重新核验并释放写锁，任务持续运行时等待也会持续。原生服务延迟卸载使退订和卸载有两个可见状态。写入结果未知时只允许核对。[Claude Code](2026-12-29-rust-claude-cli-release.md)在同一面板使用独立的进程退出判据。
