# Agent Note: Tauri 桌面与 Linux CLI 共用 Rust 网关库

Status: implemented

> 历史拓扑：本篇记录的 Tauri 同进程 Gateway 已被[Tauri 桌面仅作本机命令宿主](2026-12-20-rust-desktop-command-host.md)取代；当前桌面不运行 Bridge Gateway。以下桌面 Gateway 描述和测试只保留为演进记录，Linux CLI 服务约束仍有效。

## Problem

完整迁移同时需要带图形的 Tauri 控制台和不依赖桌面环境的 Linux CLI。两种入口要共用网关和领域能力。把旧进程模型照搬进新控制台会增加本机管理协议、锁和重启后的实例发现；把 CLI 链接到桌面运行时会引入图形依赖。

## Supersession

本篇记录的桌面与 CLI 共用 Gateway 库拓扑已部分被[Tauri 桌面仅作本机命令宿主](2026-12-20-rust-desktop-command-host.md)取代：桌面不链接或启动 Gateway；Linux `bridge-cli` 是唯一服务入口，仍可在交互控制台退出后保留服务。主窗口关闭即退出、Linux CLI 使用文件锁和 pidfd 而非本机 Unix socket的规则见[桌面退出与无套接字 CLI 服务控制决定](2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)，其中桌面 Gateway 语义同样已由当前决定更新。

## Decision

根 Cargo workspace 用 `bridge-gateway` 库承载 Axum 服务。Tauri 桌面进程持有 `RunningGateway`，通过 Rust 函数启停网关并访问本机管理能力。当前关闭主窗口或从托盘选择“退出应用”都会先停止网关，再退出桌面进程。

Linux 分别构建 `bridge-cli` 和 `bridge-desktop`。两者直接链接网关库，各自拥有前台入口、设置与退出行为。CLI 不依赖 Tauri、GTK、WebKit 或系统托盘。桌面版通过 Tauri `invoke` 适配现有控制台页面。两种入口都由嵌入的网关提供 Web 工作台、认证和 CSRF 校验。WSL 下的开发方式见[Linux 文件系统构建工作流](../process/2026-12-16-wsl-cargo-linux-storage.md)。

首次运行的 CLI 控制台按 Codex 目录、端口、可选局域网 IPv4 地址、密码和确认密码初始化新资料目录。界面检测并提示本机可用私网地址，用户可输入多个地址；无效字段会重新取得焦点。方向键或 Tab/Shift+Tab 在字段间前后切换，Enter 前进并在末项保存。CLI 不接受 `serve` 子命令。启动后 Ctrl+C、Q 或关闭终端只结束控制台，网关脱离终端继续运行；重新启动 CLI 连接现有实例，只有界面内 S 后 Y 才停止网关。服务状态以资料目录中的固定文件锁与原子状态记录协作，并经 pidfd 核验后发送停止信号；不建立 CLI 管理 socket。桌面 Tauri 退出后不保留后台网关。

本地 Codex 仍为只读适配器。网关运行时独占资料目录。控制台停止和配对操作都要匹配当前实例 ID，远程网页不能直接发起管理操作。

## 当场审计

- [桌面 Gateway IPC 旧方案](../../archived/architecture/2026-12-16-rust-gateway-control.md)保留历史安全理由；当前 Tauri 本机管理由[命令宿主决定](2026-12-20-rust-desktop-command-host.md)通过本地命令处理，不连接 Bridge Gateway、不使用 `invoke` 管理网关，也不使用 desktop named pipe/Unix socket。
- [桌面事件总线](2026-11-30-desktop-event-bus.md)、[网页更新订阅](2026-11-30-gateway-update-subscriptions.md)仍约束事件含义与重连补读，本机 Tauri 命令不承接网页订阅。
- [SSH 与 CLI](../feature/2026-10-14-codex-cli-access.md)、[WSL](2026-10-24-codex-wsl-unified.md)、[网络设置](../feature/2026-11-29-network-settings-restart.md)、[VNT 云通道](2026-12-02-vnt-cloud-transport.md)及[来源与能力](2026-12-09-client-provenance-and-capabilities.md)的客户端身份、远端操作确认、授权和目标平台约束继续有效。
- [完整迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)继续记录未完成业务和跨平台验收。

## Alternatives considered

独立网关可以在控制台退出时保留手机访问，并从新窗口重新接管；此方案增加本机 IPC、端点权限、实例记录、密钥轮换和跨平台测试，还需另行定义桌面和 CLI 的双重所有权。早期同进程 Tauri 实现曾由托盘把窗口关闭与应用退出分开处理；该行为先由[桌面退出与无套接字服务控制决定](2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)更新，桌面 Gateway 后由[Tauri 桌面仅作本机命令宿主](2026-12-20-rust-desktop-command-host.md)移除。Linux 服务器没有 Tauri 窗口，因此单独构建不链接图形框架的 CLI；当前只有该 CLI 提供 Gateway 服务。

## Testing

Windows `cargo test --offline --locked --workspace`、`cargo clippy --offline --locked --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check`、依赖边界脚本和既有桌面前端回归通过。Debian 13 x64 在 ext4 缓存内完成工作区测试、Clippy 和 CLI/桌面分开构建。Linux 伪终端集成测试实际输入无效局域网地址，确认焦点返回该项，修正后保存，再在控制台确认停止；单测另验证字段双向导航和不暴露密码。此前隔离 Xvfb、Openbox 与 D-Bus smoke 验证了当时的托盘隐藏行为，该行为已由[当前退出与 CLI 控制决定](2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)取代，不作为当前关窗语义的验收证据。所有 Linux 测试只使用临时空 Codex 目录。远端 CI 尚未执行，浏览器 Rust 网关烟测也尚未在本轮本地运行。

## Consequences

当时的桌面预览 PID 和网关 PID 相同；主窗口关闭或托盘退出后网关释放 HTTP 端口并结束监听任务。该进程与 listener 结果是历史 smoke，不代表当前 Tauri 桌面提供 Gateway。当前桌面由命令宿主决定约束；需要持久运行的 Linux Gateway 服务只能由 `bridge-cli` 独立托管。

Linux CLI 首次配置具备可返回修正的 Codex home、端口、局域网 IPv4 和密码字段；没有 `serve` 子命令。新应用资料目录和旧版目录隔离。当前预览仅只读 Codex 历史，未迁移旧设置、原生写入、SSH/WSL 助手、其他 Agent、云与旧桌面升级。Windows Rust 检查和 Debian 13 x64 编译/虚拟显示验收不等同于 macOS、ARM64 或真实发行版的原生验收。
