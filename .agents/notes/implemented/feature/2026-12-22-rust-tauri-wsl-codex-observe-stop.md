# Agent Note: Rust/Tauri WSL Codex 状态观察与精确停止

Status: implemented

## Problem

Windows Tauri 已提供登记 WSL Codex 目标的会话列表和历史页，但不能观察当前线程是否加载、是否有活动 turn，也不能在用户明确选择后安全停止一个精确 turn。旧停止契约在 helper crate 中已有 owner 校验和持久回执，却没有当前 Tauri 命令/界面入口。

## Decision

在现有 HostId-only WSL 命令上增加 `codexWslObserve({hostId,thread})` 与 `codexWslStop({hostId,thread,turn,request})`。Tauri 仍不运行 Gateway、管理套接字或 Python。

- Console 只按本机 `WslTargetRegistry` 的精确 HostId 解析已登记且启用目标。请求 DTO 拒绝额外字段；浏览器不能提交发行版、用户、Codex home、helper 路径、SSH alias 或任意命令。
- `bridge-app::SessionObserver::active_turn_id` 只读取已经加载的线程；Codex helper 先确认 thread 在 `thread/loaded/list` 中，再读取 `thread/read includeTurns:true`。它不调用 `thread/resume`、不激活会话、不发送写请求。helper 协议升级为 v6 typed `ActiveTurn`；不兼容的 v1–v5 helper 失败关闭。
- Observe 先核验响应 HostId/thread 和远端只读 owner 标记，再投影 `loaded`、有限状态、活动 turn ID 与 `canStop`。只有 `loaded=true`、`status=active` 且存在合法 turn ID 才授权 UI 显示 Stop。
- Stop 再次按 HostId 解析登记目标，验证 thread、turn 与 request UUID，使用有界 writer 槽及 30 秒超时，并通过 `WslRemoteWriterFactory` 调用目标 Linux x64 helper。helper 在目标用户身份下复核 owner 和当前 active turn，并通过私有持久 SQLite 回执先记 `unknown` 后派发；同一 request 永不再次派发，结果未知不会自动重试。
- Overview 要求用户显式点击读取目标、会话、运行状态；停止还要求本机 `confirm`。未知结果时 UI 保留同一 request UUID，只有再点击“核对停止结果”才查询同一请求；已接受或拒绝后需重新观察才允许新的操作。目标或资料变更的迟到响应会丢弃。
- 每次 helper 调用前都被动精确匹配当前运行的 WSL distribution。WSL CLI 没有原子 check-and-exec，distribution 可在被动检查后停止，随后的 `wsl.exe --distribution ... --exec` 可能重新唤醒它；本决定不声称消除该竞态。WSL ARM64 继续不支持。

该写入口只增加精确 Stop；不开放 WSL resume、send、审批、创建、账号、终端、通用 RPC 或 Python fallback。它接续[WSL 精确停止 helper 决定](2026-12-19-rust-wsl-codex-stop.md)和[当前 Tauri WSL 列表/历史读取](2026-12-22-rust-tauri-wsl-codex-sessions-history.md)，并由[Windows Tauri WSL 迁移说明](../../../../docs/windows-rust.md)记录可见能力。

## Existing decisions reviewed

- [WSL helper 路由](../architecture/2026-12-18-rust-wsl-readonly-helper-routing.md)：继续从受信登记 target 构造 WSL transport，不复用 SSH HostId。
- [WSL 精确停止](2026-12-19-rust-wsl-codex-stop.md)：沿用目标 owner 复核、精确 active turn、一次性 request receipt 与 unknown 不重放。
- [桌面命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)：所有新增动作在桌面进程内，不创建 HTTP Gateway、named pipe、Unix socket 或后台服务。

## Alternatives considered

- **继续只提供列表与历史** — 不满足用户显式中断 WSL 活动任务的能力，拒绝。
- **把任意 turn ID 当成可停止依据** — UI 可能针对旧 turn 或停止新 turn；改为先显式读取活动 turn，且目标 helper 在写入前重新核验。
- **让浏览器直接选择 WSL distribution、user、home 或执行命令** — 扩大目标混淆和命令注入面；只接受 HostId 并从 Rust registry 解析。
- **结果未知后生成新 UUID 自动重试** — 可能重复中断；同一次 UI 操作保留 request ID，helper receipt 对重复 request 只返回既有状态。
- **启用 resume/send/approval 等其他 WSL 写入** — 这些操作需要独立 owner/任务/unknown-result 合同，不能由 Stop 能力推导授权。

## Consequences

Windows Tauri 现在可以对已登记运行 WSL target 的已加载 Codex 线程提供只读状态核验，并由用户明确确认后尝试停止精确活动 turn。Linux/macOS 的桌面 WSL 能力保持不可用；本机 WSL CLI 检查/调用竞态仍存在。版本 6 helper 升级不兼容旧 helper；真实 WSL helper、会话写入和停止结果仍需独立 Windows 验收，合成测试不能替代。Unix UID 与 no-follow 文件打开原语由 `bridge-platform` 提供，`bridge-desktop` 不直接依赖 `libc`。

## Verification

- `node --test tests/rust-tauri-wsl-sessions-ui.test.cjs`：6 项通过，覆盖源/嵌入资源同步、HostId-only IPC、显式 observe 后才出现精确 stop、accepted 状态、未知结果不自动派发以及同一 request UUID 核对。
- Linux ext4 `bash scripts/cargo-linux.sh test --locked -p bridge-desktop -p bridge-app -p bridge-codex -p bridge-transport -p bridge-remote`：`bridge-app` 9 项、`bridge-codex` 134 项/1 项忽略、`bridge-desktop` 93 项、`bridge-remote` 6 项 + stdio 集测 1 项、`bridge-transport` 29 项全部通过。覆盖 active-turn v6 wire contract、未加载/空闲/活动/错误 turn ID、HostId 与 request 收紧、stop receipt unknown 不重放。
- `bash scripts/cargo-linux.sh fmt --all -- --check`、上述五包 `cargo clippy --locked --all-targets -- -D warnings`、`cargo check --locked --target x86_64-pc-windows-msvc -p bridge-desktop --features installed-windows-package`、`git diff --check` 和 `npm run verify-notes`（629 篇）通过。
- `bash scripts/cargo-linux.sh package-linux remote` 构建并导出协议 v6 Linux x64 helper，摘要 `61b8226e3fd41617810967db0f6039f05eb33d608bfe7a42839046ec7449c710`；`package-rust-windows.ps1` 成功打包，`test-rust-windows-preview-install.ps1` 隔离安装/崩溃恢复/幂等/回滚测试通过。
- Windows 预览事务 `.local/windows-preview/20261222-023936-602/record.json` 为 `installed`，安装 EXE SHA-256 `6054e52d020d44e185a7838e862eed963a7251725a5b82d6c9989ea2f92d70b6` 与事务清单一致；新进程 PID `8232` 正常运行，Bridge TCP listener 为 0。Native UI 自动化桥退出，未做截图级界面确认。
- 未启动真实 WSL helper、未写入真实 WSL Codex 会话或执行 stop；真实 Windows WSL 与活动 turn 验收仍待单独用户操作。
