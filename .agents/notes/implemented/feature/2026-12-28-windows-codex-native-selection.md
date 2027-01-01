# Agent Note: Windows 原版 Codex 账号页的停止态接入切换

Status: implemented

受管 CLI 服务在正常退出并完成停止态复核后也使用本篇的文件事务。见[共享服务正常退出](2026-12-28-windows-codex-account-drain.md)。

## Problem

桌面和 CLI 共用 Codex 目录。用户从原版账号页选中 Rust API 档案时，端点与登录分属两个文件。只替换其中一个就中断，重启时可能把上一个账号的认证送往另一个端点。独立目录、外部控制器、旧档案和运行中的任务各有自己的授权范围。

桌面正常退出可能已经提交而尚未确认。主窗口消失不代表记录中的适配器和 writer 全部退出；账号列表签发确认后也可能出现新的退出记录。只检查窗口或一次进程清单会让账号事务绕过这份持久化保护。

## Decision

Windows 的本机账号列表按已登记入口和目录对象签发限时的一次性选择。接受同一版本的私有 API 或该目录保存的原生接入，默认入口还可[选择旧档案](2026-12-28-windows-codex-saved-selection.md)。原版切换确认仍要求结束任务。全局写门禁、资料锁和账号回执覆盖原生写入，进程、控制端点、未决操作和文件在落盘前复查。原生配置交给外部管理或仍有运行者时拒绝停止态操作。

用当前 Windows 用户保护恢复材料。先解除旧认证，再写入两种提供商共用的端点，最后安装目标认证。中断后由用户显式核对，同一请求只能确认已落盘的目标或恢复已知过渡状态。保留初次切换前的原生文件，供用户从同一列表选回。

账号列表被动检查同一目录的 `bridge-desktop-runtime/records/normal-quit.json`，不创建生命周期目录。选择与恢复在认证、服务排空、文件替换和结果核对期间持有共享 `initialize.lock`，每个写入检查点重新读取退出记录。只接受当前 `version:1`、`phase:submitted` 的完整记录，并核对全部 App、适配器和 writer 的 PID 与创建代次；任一原代仍存活、身份读取失败、记录损坏或文件保护无法核验时拒绝写入。全部原代已退出时保留原记录并允许重新进行本次核验，不删除或重放退出请求。

Windows 私有 SID、受保护 ACL、目录固定、链接检查和首字节文件锁由 `bridge-platform::codex_private` 共用。`CodexDesktopLifecycle` 只提供账号事务的共享排他与退出记录保护，不取得运行中 Codex Desktop 的控制权。

## 当场审计

[私有档案](2026-12-24-rust-tauri-codex-api-archive.md)负责编辑和导入，[旧账号预检](2026-12-22-rust-tauri-account-switch-preflight.md)约束只读的旧 ChatGPT 行。复用[全局写门禁](../architecture/2026-12-21-rust-tauri-global-write-gate.md)和[持久回执](../architecture/2026-12-21-rust-account-switch-durable-receipts.md)。[WSL](2026-12-23-rust-tauri-wsl-client-profiles.md)和[Claude Code](2026-12-28-windows-claude-cli-profile-switch.md)操作各自的原生目录。活跃提案及否决记录没有可整体取代的决定。总体验收见[迁移方案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)。

## Alternatives considered

先写目标登录可以少写一次文件，但崩溃后旧地址可能收到新登录。用原生服务在线切换可以保留桌面窗口，还需要覆盖全部运行者的空闲及重启核验，停止态仅在确认退出后才可用。

只检查 App 进程能够复用已有停止态清单，但不能证明退出记录中的独立 writer 已退出。只在列表读取记录可以少持有一把锁，却无法覆盖确认后提交退出的竞争窗口。因此事务复用既有初始化锁并在写入处复查，保留无法确认的记录供人工核对。

## Testing

Windows x64 的 `cargo test --locked --offline -p bridge-platform -p bridge-desktop --all-targets --no-fail-fast -- --test-threads=4` 为平台 52 项、桌面 174 项通过，桌面另有 16 项忽略；夹具子进程不重复计数。Codex 账号定向组为 8 项通过、3 项原生专项忽略。回归覆盖确认签发后出现未确认退出记录或共享初始化锁时拒绝写入，以及独立配置移除、默认目录变更、活动档案保护、重复请求、目录和凭据漂移、外部控制及未决操作。平台专项覆盖全部 writer 代次、不可读取身份、重复 PID 键、完整记录大小、私有 ACL、硬链接和锁排他；Debian 的 5 项记录解析测试通过。

原生专项使用完整 Codex `0.180.0` 包和短路径 `TEMP` / `TMP`，在 Cargo 外直接执行编译后的测试程序。在线 API 更替与共享服务排空两项通过；停止态文件事务与中断恢复一项另行通过。清空旧认证、写入新端点后分别中断，显式核对恢复原文件；写入新登录后核对已提交结果并读回 API 登录、模型及两个提供商端点。恢复前插入无法核验的正常退出记录，确认原生文件、退出记录与完整账号回执保持不变，移除夹具记录后才继续显式恢复。原生 API、端点和进程使用真实实现，登录材料与进程过滤使用隔离夹具，不代表实际在线 ChatGPT 授权或 GUI writer 验收。

当前三个原生顶层用例使用生产 `LocalRuntime` 定位器从隔离空目录选择完整 Codex `0.180.0` 包，覆盖停止态恢复、同路由 API 退出后切换和共享服务排空。生产凭据导出请求已移除，旧在线未知回执在原服务存活时不能按目标文件判定成功；补充原生反例通过。当前规则和能力缺口见[当前协议账号事务](../architecture/2026-12-30-current-codex-account-runtime.md)。

停止态恢复夹具不再调用 `getAuthStatus`。API 路由由当前 `account/read` 读取；合成 ChatGPT 登录的原生解析由同一完整 CLI 包执行 `login status` 检查。当前 CLI 的该命令读取登录存储，不代表既有服务缓存或在线 ChatGPT 授权。原生配置读取与状态命令前后均比较配置、认证的字节摘要及文件身份；状态进程限定 12 秒，超时回收。状态命令的临时目录与 `CODEX_HOME` 并列，避免当前 CLI 因 home 位于系统临时目录下而拒绝创建路径别名。改动后的 Windows 账号定向组 8 项通过、3 项默认忽略；短路径临时目录下单独执行停止态恢复原生顶层用例，1 项通过。未重跑另外两个未受本次测试辅助改动影响的原生顶层用例。

原版列表、确认框和只读预检 UI 相关 Node 回归 98 项通过，入口见 `tests/accounts-ui.test.cjs` 和 `tests/rust-account-switch-preflight-ui.test.cjs`。原生专项的包与临时目录前提见 `tests/README.md`。Linux CLI 发行包的 Chromium / WebKit 登录、历史更新、终端和确认停服证据归各自的迁移记录。

## Consequences

用户可以从原版列表切回初次保存的原生接入。恢复材料绑定当前 Windows 用户及已登记的目录对象，移除登记或更换目录前需先切回。进程和文件复查无法锁定外部写入者。无法识别的组合保留回执并停止覆盖。运行中的 GUI writer 仍需独立接入与验收。

共享初始化锁覆盖较长的认证和排空等待，其他遵守同一锁的生命周期操作会暂时拒绝。旧记录只在全部原进程代次消失后解除账号写入阻塞；此结果不证明运行中 GUI 的任务空闲，也不替代其独立接入与现场验收。
