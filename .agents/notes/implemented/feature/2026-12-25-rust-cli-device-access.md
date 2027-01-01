# Agent Note: Linux 控制台管理直连设备和手机配对

Status: implemented

## Problem

Gateway 已能校验配对、按设备汇总用量和撤销登录。桌面转为本机命令宿主后，Linux 控制台只能确认停服。服务脱离终端后仍持有认证账本，另一个进程直接改 SQLite 会被下次登录覆盖，也无法及时关闭已撤销的订阅。

## Decision

[Preview 4](../process/2026-12-28-upstream-preview4-rust-tauri.md) 将局域网链接改为 HTTPS。旧 Rust 可信登录在手机提交新设备证明后，控制台按 R 刷新，再选中等待确认的原设备。按 C 输入手机显示的六位码，回车后按 Y 确认。核验请求与设备 ID、当前网关代次和五分钟有效期绑定。错误或过期的确认保留原登录边界。

交互控制台通过已核验的 worker 执行设备和配对命令。复用固定文件锁、限定权限的原子状态文件和 pidfd。每次只接受一个短期请求，携带实例与请求 UUID。worker 注册信号后发布状态，先取走请求再调用原有登录管理器。请求过期、响应丢失或实例变化都要求重新核对。配对链接的随机令牌只在前台内存生成，交给 worker 的只有摘要和已启用的私网入口。控制台退出不停止服务。

按 D 进入设备管理，按 P 后从已启用的私网入口选择地址。每个入口只有一条五分钟有效的链接。Esc 或正常离开控制台时撤销当前链接，已兑换的链接提示刷新设备，已登录设备需另行确认撤销。锁竞争只在请求发布前短暂等待，状态观察失败时保留原撤销目标。控制台用独立颜色完整绘制链接，伪终端按帧增量刷新时也能读到连续的地址。

同一认证账本在持锁期间检查来源 IP，将有效链接消费、旧 Cookie 轮换和新会话建立放在一次 SQLite 提交中。提交成功后才发布内存状态及登录变更信号。登录已满或存储失败时保留原授权。配对沿用五分钟内每个 IP 八次失败的限额，独立于密码封禁。旧账本缺少配对失败记录时从空表开始。

## 当场审计

[原版设备管理](../../implemented/feature/2026-12-19-rust-desktop-device-management.md)和[用量](../../implemented/feature/2026-12-19-rust-device-transfer-usage.md)保留管理动作与显示边界。[控制台生命周期](../../implemented/architecture/2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)及[套接字约束](../../implemented/architecture/2026-12-19-rust-cli-hangup-and-bridge-ipc-guard.md)约束实例控制。[认证账本](../../implemented/architecture/2026-12-19-rust-auth-access-state.md)负责过期、来源和持久化。[云传输](../../implemented/architecture/2026-12-02-vnt-cloud-transport.md)的账号和绑定独立。检索未发现与该控制台入口冲突的提案。

## Alternatives considered

公开 HTTP 管理路由可复用网页交互，但扩大了管理权限。直接写认证数据库减少前后台交互，却不能使运行中的内存状态立即失效。让后台生成完整链接后写回复文件更简单，但崩溃后会遗留可直接登录的凭据。

## Testing

Windows 上 `cargo test --locked -p bridge-gateway` 通过 143 项。Debian WSL x64 的 Gateway 与 CLI 联合测试通过 158 项，覆盖过期、容量、数据库拒绝提交、跨实例、重复信号、链接文件、控制台挂断和重新接管。两端各忽略一个由浏览器单独驱动的显示设置夹具。两端对应包的严格 Clippy 通过。

[网关验收脚本](../../../../scripts/smoke-rust-web.cjs)通过真实伪终端验证改名、用量、确认或取消撤销、封禁及解封。在隔离网络命名空间运行 `--pairing`，Chromium 和 WebKit 窄屏均通过原版页面完成登录、刷新、撤销及重复兑换拒绝。配对片段仅出现在终端与浏览器，账本和控制文件中未检出测试令牌。真机扫码、独立手机与外部网络仍待验收。

## Consequences

控制台能直接管理在线登录并让已撤销的订阅失效，确认对象绑定设备 ID 或 IP。多个终端管理同一网关时会竞争短期锁。进程被强杀或异常退出且撤销请求未送达时，尚未使用的链接会保留到期，重新为同一入口生成链接会覆盖旧授权。
