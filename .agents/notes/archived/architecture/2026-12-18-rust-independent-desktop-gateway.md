# Agent Note: Tauri 桌面与 Rust 网关分离进程

Status: implemented
Archived: 2026-12-19

## Supersession

本文记录当时已经落地的桌面 sidecar Gateway 与本机 IPC 实现；当前 Windows/macOS/Linux Tauri 改为同进程持有 `RunningGateway`，正式退出先停网关，移除 `bridge-gatewayd`、`bridge-control` 与桌面 named pipe/Unix socket，权威决策见[桌面内嵌 Gateway](2026-12-19-rust-desktop-embedded-gateway.md)。Linux CLI 保持独立服务模式，但使用自己的控制路径，不依赖本文描述的 desktop control crate。下文的旧包测试、安装和进程证据仅代表当时的 sidecar 版本。

## Problem

迁移目标要求 Tauri 只管理桌面控制台，完全退出控制台后本机 Gateway 仍继续服务；重新打开控制台时应能接管同一个实例。当前 Tauri `Console` 持有 `GatewayHost`，`RunEvent::Exit` 调用 `shutdown()`，因此进程退出会停止 HTTP listener。Linux `bridge-cli` 已使用脱离终端的 worker 与本机 Unix socket，但桌面端仍将 Gateway 嵌入 Tauri。当前同进程选择记录在[桌面与 Linux CLI 宿主决策](../../implemented/architecture/2026-12-16-rust-single-process-hosts.md)，与完整迁移目标不一致。

## Decision

桌面 Tauri 只作为控制端，Gateway 由同一 Cargo Workspace 中的独立 `bridge-gatewayd` Rust 进程运行并独占 Gateway 资料目录。Tauri 根据配置的 `autoStart` 在启动时连接或启动 worker，通过私有本机管理协议查询状态、停止指定实例和签发配对；窗口关闭、Tauri 退出或控制端崩溃都不隐式停止 Gateway。重新打开 Tauri 时重新核验并接管现有实例。Stop 与 Pairing 请求必须携带最近读取的实例 UUID，实例不匹配时拒绝。

管理协议使用最大 64 KiB 的长度前缀 JSON 类型化帧、请求超时和独立的管理端点，不增加 HTTP/TCP 管理端口。Windows 使用 `codex-mobile-bridge-gateway-v2-<profile digest>` 命名管道、当前 SID ACL、拒绝远程客户端，并核验客户端/服务端 PID、SID 和程序镜像。Linux/macOS 使用 `/tmp/cmb-gateway-<uid>/<profile digest>-v2.sock`、私有父目录、0600 socket、同用户与服务端程序身份校验。IPC 仅授予本地控制权限，不继承网页认证权限。控制端通过安装目录旁的绝对路径启动 worker，关闭标准流并禁止 Tokio 在控制端 drop 时杀死子进程；不使用缓存 PID 定位或终止 Gateway。

Linux `bridge-cli` 保持退出 TUI 后 Gateway 继续运行、只有交互界面显式停止的行为，并与桌面共用 `bridge-control`。Windows 预览包包含 `bridge-gatewayd.exe`；Linux 桌面包包含同目录的 `bridge-gatewayd`。现有 Web 认证、CSRF、资料目录独占锁、同用户边界、服务实例 UUID 和不按 PID 杀进程约束继续适用。旧版资料迁移、更新时用户态 worker 的身份确认与替换、远端 helper 来源认证仍是独立工作，不因本决定而宣称完成。

## 当场审计

- [同进程 Tauri 与 Linux CLI 宿主决策](../../implemented/architecture/2026-12-16-rust-single-process-hosts.md)：部分重叠。保留 Linux CLI 的独立 worker 与交互停止规则；本篇取代其“Tauri 退出后停止 Gateway”的桌面生命周期决定，不改该笔记记录的 CLI 入口和 ratatui 行为。
- [独立网关本机管理通道](../../implemented/architecture/2026-12-16-rust-gateway-control.md)：本机 IPC、同用户和实例匹配约束有效；其当时被同进程方案取代的生命周期状态由本篇重新启用并跨平台实现。
- [完整 Rust + Tauri 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：恢复桌面控制台与 Gateway 生命周期隔离这一原始目标；三平台验收和旧运行链退役门槛保持不变。

## Alternatives considered

继续在 Tauri 进程内持有 Gateway 可少一个进程和管理协议，但会在退出控制台、崩溃或更新时切断手机服务，违背已经确定的独立生命周期。以 Tauri 可执行文件的隐藏模式重启自身能复用打包产物，但会把桌面框架依赖带进长期运行进程，降低控制台与网关的构建隔离。独立 `bridge-gatewayd` 增加一个可执行文件和 IPC/升级验收成本，但保持职责边界清晰、适合独立无界面运行，故采用独立二进制。让 Tauri 自行写客户端开关 profile 可直接交互，但会绕过 Gateway 的跨 listener 写锁与原子运行状态；通过认证后的 HTTP 本机管理端点写入则要求 Tauri 借用网页登录/CSRF 权限或削弱守卫。启停操作因此复用实例核验的私有 IPC，并由 Gateway 提供 HTTP/IPC 共用的本机开关写入方法；私有端点采用 v2 名称而不兼容缺少此写操作的旧 worker。因为 Codex 的“启用”只允许手机入口，不会启动电脑 App，Gateway 客户端库存明确发出 `toggleBehavior=enable-only`，共享客户端状态文案据此避免虚报启动副作用。

## Testing

早期分离进程验收记录见过程笔记；当前 Windows 事务 `.local/windows-preview/20261218-225123-464/record.json` 使用 ZIP SHA-256 `fab7b15ce121c5dd4059cdf26f32215396b7163e3d25c24259281231fb3a3e9a`，安装后 7 个 payload 摘要匹配。该版 Tauri PID `42760` 与 worker PID `38636` 的本机 UI 通过私有 IPC 停用再启用 Codex：禁用状态短暂显示“正在停用接入…”并回读“未启用”，随后启用并回读“已启用”；Gateway HTTP `/` 和匿名 `/api/auth` 始终返回 200，worker PID 未变化，Codex PID 未操作。更晚补入的 `toggleBehavior=enable-only` 及相应前端等待文案修复尚未重新构建并替换此预览。身份过期与停止不启动另由 `bridge-control` 测试覆盖；完整真实 Codex app-server/owner 与会话仍未验收。

Linux ext4 下 `cargo-linux.sh test --locked -p bridge-control -p bridge-desktop` 通过（6 项控制单测、1 项 detached worker/HTTP/接管集成测试、2 项桌面测试），`package-linux desktop` 包含桌面与 worker。Linux GUI smoke 已更新为窗口退出、重开接管、显式停止，但当前 Debian WSL 缺少 Xvfb/Openbox 等依赖，尚未运行。macOS 编译与原生 socket/GUI 验收仍未进行。

CC Switch 与 Magpie 的 Rust 合成目录契约随 `cargo test --locked -p bridge-codex -p bridge-gateway` 通过（143 项通过、1 项忽略）。本机 Magpie `/v1/models` 无凭据只读请求返回 200 和 13 项。显式忽略的 Windows 真实目录 smoke 在 owner 预检阶段因 Winsock 10061 拒绝，未发送 `config/read` 或 `model/list`。当前没有可用 CC Switch 活动 profile；授权 SSH 主机 `10.17.24.100` 上既有 v4 helper Magpie smoke 只证明 helper 直连，不等于当前 Windows Tauri Gateway 端到端兼容。新客户端的 Codex/Gateway 登录链和实机目录调用仍未通过。

## Consequences

桌面窗口和 Gateway 生命周期现在独立，用户关闭甚至崩溃 Tauri 时手机服务继续可用，重开控制台不重复创建服务；代价是安装包必须携带同目录 worker，更新/回滚需要识别并由用户先停止旧 worker，且本机 IPC 的权限、镜像核验和端点清理成为长期维护面。Linux CLI 与桌面当前共用私有 Unix socket 管理协议，仍只有界面内显式 Stop 能终止 Gateway。当前 Windows worker 在用户终止 Tauri 后仍运行，证明进程隔离，但不等同正常托盘退出、正式升级或配置迁移验收。Linux GUI smoke 和 macOS 原生验收未完成；完整 Windows Tauri 登录、实时 Codex owner、CC Switch/Magpie Gateway API 兼容以及 Python 运行链退役仍未完成。
