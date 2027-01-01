# Agent Note: Rust Gateway 消息管理回执读取

Status: implemented

## Problem

原版聊天工作台会在当前会话打开“消息管理”时读取网关回执，并把本机 Codex 尚未发送的队列单独显示。Rust Gateway 已经有带 owner 校验的提交回执和本机队列读取器，但 /api/sessions/{id}/message-management 仍没有 Rust 入口，原界面在 Rust 会话上无法得到统一响应。把旧 Python 的可变队列账本直接复制到 Rust 会重新引入第二个消息派发所有者。

## Decision

Linux bridge-cli 的 Rust Gateway 现在提供经过登录、host=local 和 live Codex owner 校验的 GET /api/sessions/{id}/message-management。请求中的回执 UUID 最多 16 个，服务端只按当前 owner、thread 和 UUID 读取 Journal 中已有的 accepted、rejected、unknown 或 notFound 状态；读取不会预约、完成或重放任何写操作。

返回值复用原版消息管理字段，包含稳定版本、空的 Rust Gateway queue、回执列表、当前安全的 draftAccountIdentity 和全部关闭的可变能力。Rust Gateway 没有独立的 Python submission ledger，因此不伪造队列正文或编辑、排序、撤回能力。当前 live owner 的来源为 Rust 可恢复会话时，未知写入仍只能通过已有回执显示为待核对，不能自动再次发送。

如果 live owner 是 Desktop，入口复用 LiveCodexThread::native_queue 的只读投影，并在读取前后比较当前账号身份。读取失败、身份为空或身份发生变化时不返回部分队列。没有 live owner 时仍返回认证后的只读空快照，回执显示 notFound，不会猜测运行时身份或读取未核验资料。

Journal::status 只使用 owner fingerprint 查询，不接受前端提交的账号、runtime、路径或凭据。Tauri 继续不链接 Gateway，Windows 本机命令宿主和原版桌面界面不增加消息管理专用控件；共享工作台只沿用已有 URL 和面板。

## 当场审计

- [Codex 本机待发队列与历史正文的只读投影](2026-12-24-rust-codex-local-queue-and-history.md)已实现 LiveCodexThread::native_queue，本篇补上 Linux Gateway 的 HTTP 读取入口，并保留该笔记的身份复核边界。
- [消息管理同步 Codex 桌面队列](../bug-fix/2026-11-20-native-codex-queue-readback.md)继续定义原生队列只读展示和失败与空队列的区分；本篇没有把原生条目导入 Rust 回执账本。
- [显式恢复与纯文本发送](../architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)继续约束 live owner、未知结果和不可重放写入。
- [桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)保持 Tauri 无 Gateway、无 HTTP listener 和无 Bridge IPC 的边界。

## Alternatives considered

把旧 Python submission ledger 和编辑、排序、撤回逻辑完整移植到 Rust 可以恢复更多按钮，但会产生第二套派发状态并要求定义跨运行时 writer 所有权，因此没有在本切片中开放。直接让前端把本地草稿当作服务端回执可以减少后端工作，但无法区分 owner 变化和未知结果，也会错误清理新草稿，因此拒绝。对未恢复的 thread 通过索引或客户端自报字段重建 owner 可以显示更多历史回执，但不能验证 runtime generation 和原始 owner fingerprint，因此保持空只读快照。

## Consequences

原版消息管理面板现在能通过 Rust Gateway 读取当前已恢复会话的持久回执，并能复用未来可接入 Desktop live owner 的原生队列投影。Rust 不会因为 GET 请求触发 Codex resume、发送、撤回、编辑或排序，未知结果继续要求用户核对原生会话。

Rust Gateway 目前不能管理其自身提交队列，也不能在 live owner 断开后恢复回执的 owner fingerprint；这会使断线后的未知回执显示为 notFound，属于故意的 fail-closed 边界。Windows Tauri 没有调用该 HTTP 入口。真实 Linux Gateway、真实 Codex owner、未知网络结果和真实原生队列仍需单独 smoke，合成测试不替代现场验收。

## Verification

- cargo test --locked --offline -p bridge-storage 通过，122 项测试覆盖只读 Journal::status、接受结果、owner generation 改变和既有回执不可重放规则。
- cargo test --locked --offline -p bridge-gateway 通过，126 项测试覆盖认证后的消息管理空快照、未登录拒绝、回执字段和可变能力关闭；Gateway 定向用例单独通过。
- cargo clippy --locked --offline -p bridge-gateway -p bridge-storage --all-targets -- -D warnings、cargo fmt --all -- --check 和 node scripts/check-rust-boundaries.cjs 通过。
- 尚未运行真实 Linux Gateway/真实 Codex 会话、Windows 安装包替换或第三方设备请求；这些证据不能由本切片的合成测试推断。
