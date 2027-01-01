# Agent Note: Tauri 本机 WSL 运行发行版被动探针

Status: implemented

## Problem

Windows Tauri 需要向桌面页面报告当前正在运行的 WSL 发行版，但本轮只允许做被动状态观察。复用旧 WSL 会话扫描、目标登记或启动逻辑会唤醒发行版、执行 distro shell，或重新引入 Python/Gateway 与桌面管理 IPC。命令失败也不能被解释成空清单，否则页面会把“状态未知”误判为“没有运行发行版”。

## Decision

`bridge-platform::wsl::running_distributions()` 继续作为唯一平台探针，Windows 只执行 `wsl.exe --list --running --quiet`。命令没有 `--distribution`、`--exec` 或 `--user` 参数，stdin/stderr 关闭、窗口隐藏并设置超时，因此不会启动或唤醒任一发行版，也不执行 distro shell。严格解析 UTF-8/UTF-16LE 输出，失败、超时、非零退出、乱码、重复/危险名称和超限结果均保持错误。

Tauri 暴露 `wslRunningDistributions(null)`，只接受 `null` 参数并直接调用平台探针；不读取 Python、Gateway、旧 WSL registry 或会话文件，不创建本机命名管道/Unix socket，也不迁移 WSL 会话读写、停止或账号管理。成功返回 `{status:"ready",distributions:[...],passive:true}`；任何失败（包括非 Windows 平台）返回 `{status:"unknown",distributions:[],passive:true}`。未知状态不会伪造为空清单或触发重试/启动行为。

## Alternatives considered

复用 `wslTargets(null)` 只能读取已登记目标，不能说明发行版当前是否运行，且会把目标资料边界与运行态探针混在一起，因此不采用。逐个执行 `wsl.exe --distribution <name> ...` 能获取更多信息，但会唤醒发行版并执行 shell，违反被动探针边界，因此拒绝。让页面传入发行版名、用户或命令参数会扩大攻击面并允许写入/唤醒路径，命令固定为严格 `null`，不接受客户端参数。失败时返回 `[]` 看似易用，却丢失未知状态语义，故统一 fail closed 为 `unknown`。

## Consequences

Windows Tauri 页面现在可以安全区分“探针成功且没有/有运行发行版”和“无法确认 WSL 状态”，而不会启动 WSL 或依赖旧运行时。该命令仍然只是只读前置观察，不发现 Linux 用户、不读取 `CODEX_HOME`、不登记目标、不访问 Codex 会话，也不能消除运行检查与未来 helper 调用之间的停止竞态。Linux CLI/桌面没有 WSL 实现时同样返回 `unknown`；本轮不构建或替换安装包。

## Verification

- `bridge-platform` 的 WSL focused tests 通过，覆盖 UTF-8/UTF-16LE、BOM、空输出、重复/危险名称和输出上限；Windows 命令参数测试固定为 `--list --running --quiet`。
- `bridge-desktop` focused tests 通过，覆盖 ready/unknown/超限 fail-closed 投影和非 `null` 参数拒绝。
- `tests/rust-wsl-running-ui.test.cjs` 通过，确认 `bridgeDesktop.wslRunningDistributions()` 只发出 `desktop_action`，payload 为 `value:null`。
- `cargo fmt --all -- --check`、`cargo test --locked -p bridge-platform wsl`、`cargo test --locked -p bridge-desktop wsl_running`、`node --test tests/rust-wsl-running-ui.test.cjs` 通过。

## Related decisions

- [Rust Windows WSL 运行发行版探测](../architecture/2026-12-18-rust-wsl-running-inventory-probe.md)
- [Tauri 本机 WSL 目标只读投影](2026-12-20-rust-tauri-wsl-targets-readonly.md)
- [Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)
