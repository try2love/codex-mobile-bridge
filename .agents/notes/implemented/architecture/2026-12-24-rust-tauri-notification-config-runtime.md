# Agent Note: Rust/Tauri 本机通知配置运行链

Status: implemented

## Problem

原版 desktop/ 通知设置界面已经暴露 ntfy、Bark、PushPlus、Webhook、凭据读取、配置保存和测试按钮，但 Rust/Tauri action 仍未接线。旧 Rust save 直接拒绝所有外部通知开关，snapshot 返回空通知对象，导致复用界面在 Windows 预览中无法读取已保存密钥，也无法保存或测试通知配置。移动事件收件箱和聊天监控属于 Linux Gateway 服务能力，不能通过桌面端补出 HTTP 服务。

## Decision

bridge-desktop 直接复用 bridge-providers::notifications 的配置校验、敏感字段保留、Webhook 命名端点和请求构造逻辑。Tauri snapshot 只返回普通设置、hasToken/hasBarkKey/hasPushplusToken 标记及脱敏 Webhook 行；显式 readCredentials 才返回本机配置中的对应秘密。save 允许保存第三方通道配置，仍拒绝 mobileEnabled 和 mobileAppLinks，因为 Windows Tauri 不承载移动收件箱或 Gateway。

新增 action 运行路径如下：

- readCredentials 读取 ntfy、Bark、PushPlus 或指定 Webhook 的本机秘密，并拒绝未知字段。
- webhookEndpoint 使用 Rust 既有 upsert/delete 校验和原子 JSON 写入，返回新的脱敏快照与选中端点。
- notificationWatches 只读列表返回空集合；写入明确提示聊天提醒由 Linux bridge-cli 提供，不伪造桌面监控。
- testNotification 在 Rust 构造 ntfy、Bark、PushPlus 或 Webhook 请求，限制响应正文 64 KiB、关闭 HTTP 重定向、对 loopback 禁用系统代理，并按通道校验响应状态和安全 JSON 结果。请求错误只返回固定安全消息，不回显 URL、Token 或下游正文。

桌面与 Linux 网关复用 provider 的测试请求和回执校验。飞书、钉钉签名使用发起测试时的系统时间，固定时间只用于协议夹具。ntfy 按 HTTP 成功状态接受回执，包括空正文。两个宿主逐块检查响应上限，收到超限块立即结束读取。只有 Webhook 通道接受端点 ID，省略时沿用默认端点，非法 ID 不能改投默认端点。桌面独立保存 Webhook 和总表单保存共用写门禁与资料锁，避免读改写互相覆盖。总表单在基本配置和目录核验通过后才写入 Profile，随后原子发布通知。发布报错时在同一把锁下恢复原 Profile，首次配置则移除本次新建的 Profile。该补偿处理保存返回错误，两次文件替换间的进程崩溃仍需单独恢复。

该切片不把移动事件、入口地址通知、第三方后台生产或 iOS/HarmonyOS 投递标记为 Windows 能力。Linux bridge-cli 仍是唯一持续运行的 Gateway 和移动通知入口，Tauri 不启动 Gateway、不监听 HTTP、不创建 Bridge 管理 IPC。

## Alternatives considered

### 继续拒绝所有通知设置

这会让原版设置界面在 Rust/Tauri 中无法使用，并使 adapter 已暴露的凭据和 Webhook action 变成未知操作。复用 provider 校验逻辑可以接通本机配置而不改变桌面服务边界。

### 在 Tauri 中嵌入 Gateway 或移动事件 worker

这样会重新引入 HTTP listener、服务生命周期和移动权限范围，违反 Windows 无 Gateway 决定。移动事件和聊天监控继续由 Linux bridge-cli 处理。

### 让测试按钮接受任意 URL 或跟随重定向

这会重新开放凭据泄露和任意出站目标边界。请求 URL 继续通过 provider 的协议、主机和字段校验，重定向固定拒绝，响应大小和错误内容有界。

## Consequences

Windows Tauri 复用的原版通知界面现在可以安全保存、显示状态、读取已保存凭据并测试四类本机第三方通道。配置秘密不会进入普通快照，Webhook URL、请求头和签名密钥仍由 provider 校验和遮蔽。

Windows Tauri 不承载聊天监控或 Rust Gateway 后台事件生产；Linux bridge-cli 另行提供已恢复本机 Codex 审批/完成事件的第三方投递，范围与未迁移消费者见[Rust Gateway 实时第三方通知运行链](2026-12-24-rust-gateway-live-notification-runtime.md)。移动事件推送、云事件中继、附件和真实移动后台投递仍需后续迁移。真实 Windows 安装包中的下游服务连通性仍需实际用户配置和网络环境验收。

## Verification

- Windows 本机回环验收通过 `testNotification` 读取 ntfy 204 空回执，并在分块响应超过 64 KiB、服务端仍未结束正文时拒绝。配置测试覆盖首次保存失败、既有配置回滚、脱敏快照、凭据请求字段校验和移动开关拒绝。
- cargo check --locked --offline -p bridge-desktop --all-targets 通过；cargo clippy --locked --offline -p bridge-desktop --all-targets --no-deps -- -D warnings 通过。
- node scripts/check-rust-boundaries.cjs 通过，bridge-desktop 仍不依赖 bridge-gateway、bridge-relay 或 axum；新增 reqwest 仅用于 Tauri 出站测试请求。
- cargo fmt --all 与 git diff --check 通过。未将本机编译或合成 action 测试描述成真实 Windows 安装、真实下游通知接受、真实移动设备后台投递或 GitHub runner 验收。

## Related

- Windows Rust/Tauri 预览（docs/windows-rust.md）
- Rust Gateway 移动事件运行链（2026-12-24-rust-mobile-events-runtime.md）
- [Rust Gateway 实时第三方通知运行链](2026-12-24-rust-gateway-live-notification-runtime.md)
- Rust Gateway 移动更新运行链（2026-12-24-rust-mobile-update-runtime.md）
- Rust/Python 残留审计（2026-12-24-rust-python-residual-audit.md）
