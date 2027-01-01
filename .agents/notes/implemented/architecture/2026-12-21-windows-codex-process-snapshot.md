# Agent Note: Windows Codex 只读进程身份快照

Status: implemented

## Problem

未来账号切换需要在修改配置之前知道目标 Codex Desktop 或 CLI 进程是否仍存在，以及它具体对应哪个可执行映像和 Windows 用户。PID 或进程名都可能歧义或被复用；权限不足和映像路径不明确也不能作为“没有进程”来处理。这个检查必须保持只读，并且不能把某个进程仍存活解释为其任务空闲。

## Decision

`bridge-platform::snapshot_processes_for_executable` 只接受绝对、canonical、普通文件系统中的普通文件路径；路径任一组件是符号链接或 Windows reparse point 时拒绝。Windows 先用 Toolhelp 快照按不区分大小写的可执行文件 basename 找候选，然后对每个候选打开仅含 `PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE` 的句柄，并完整核对绝对映像路径、`GetProcessTimes` 创建时间和进程 Token SID。扫描中候选无法打开、字段读取失败、快照迭代失败或身份在复核期间变化时返回错误；不得把失败解释成空结果。只有完整枚举并成功检查所有 basename 候选后，`Ok(Vec::new())` 才表示没有该路径的运行进程。

快照返回 PID、创建时间 100ns tick、完整映像路径及 SID。它没有关闭、终止、重启、账号写入或任务空闲判断接口。调用者只能把错误当作身份未知；后续生命周期用例仍须单独读取任务和会话状态。非 Windows 平台返回 `Unsupported`，不降级为成功的空扫描。

刚打开的进程可能在读取映像或用户令牌期间退出，查询先报告拒绝访问，退出信号稍后才可见。成功时前后两次存活查询均立即返回。查询出错后，Windows 只在同一同步句柄上等待至多 50 毫秒。只有内核确认该进程退出才舍弃这次观察。句柄仍存活、无法打开或等待失败都保留错误。Codex 和 Claude 的账号切换共用这项判断，禁止重开 PID、重扫后猜测退出或重放写入。

在 Toolhelp 枚举前对目标映像调用 `FindFirstFileW`，核对长文件名与文件属性，同时读取该目录项的 8.3 别名。别名为空时只按长名找候选，名称查询失败时拒绝继续。候选进程报告短路径时，先把完整映像规范化再比对，仍须复核创建时间与 SID。WindowsApps 等受保护的上层目录可能拒绝逐级枚举，查询单个已知文件避免了整条路径转成短名的权限要求。

对于[Hosted 连接](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)已知的进程链，`verified_parents` 在一次 Toolhelp 枚举中查找全部目标 PID，逐项核对映像路径、长短文件名和父进程。枚举前后分别从系统获取每个目标的完整身份，整组核验发现缺项、重复、退出或代次漂移就失败。连接层另验同用户、同会话和父子创建顺序。该结果只在当次核验中使用。停止态盘点仍枚举全部同名候选。

## Alternatives considered

在 `codex_runtime.rs` 的原生 owner 核验中补一个进程列表，最容易复用已有的 Codex 特定逻辑；但该模块围绕活动 app-server endpoint，无法表达完整的可执行文件匹配扫描，而且会把一般平台进程查询和协议 owner 连接耦合起来，因此使用独立的 `process_snapshot.rs`。

使用 Shell、PowerShell 或 WMI 列进程能减少 FFI 代码，并可获得类似映像和用户字段；但命令输出及其错误处理成为安全判断来源，也增加子进程和外部工具依赖，因此使用窄权限 Windows API。

`GetShortPathNameW` 一次给出完整短路径，但需要访问父目录。遇到权限错误直接忽略短名能继续枚举长名，却可能遗漏用别名启动的进程。

## Consequences

账号事务可以在单独业务步骤中获得可复核的 Windows 进程事实，并使用 `(pid, creation_time_100ns)` 区分 PID 重用、以 SID 区分 Windows 用户。工具只做观察，不会打断正在运行的进程。严格验证会拒绝别名路径、reparse 路径及访问受限的同名候选；上层必须显示“未知”并阻止破坏性后续操作，而不能为了可用性放宽为 basename 猜测。该接口既不证明会话没有请求或审批，也不构成完整账号切换保护；将来账号用例仍要组合独立的任务/会话门禁。

缺少 8.3 名称的安装不再阻止进程观察；完整映像、代次和 SID 的核验仍决定扫描结果能否用于后续操作。

## Verification

- Windows 合成父子进程验证父子关系、创建时间、长短名和进程退出。`query_failure_is_settled_only_by_the_same_process_handle_exiting` 覆盖退出分支，活进程查询错误保留 Windows 错误 5。Claude 中断恢复在并行测试中曾遇到映像查询拒绝，定向重跑和加入同句柄等待后的四线程回归通过。

- Windows `cargo test --locked -p bridge-platform process_snapshot` 覆盖 6 项，包含无别名匹配和多字节目录中通过短路径启动的子进程。受保护安装的实际调用由 [Claude Desktop 账号命令](../feature/2026-12-25-rust-tauri-claude-native-api.md)覆盖。

- Windows `cargo test --locked -p bridge-storage -p bridge-platform`：65 项通过。合成 helper 由当前 Rust 测试二进制派生并阻塞在 stdin，只断言该 helper 的 PID、映像、创建代次和 SID；路径用例拒绝相对及非规范输入，空结果用例扫描一个未运行的独立临时映像。测试仅清理自身创建的子进程。
- WSL Linux ext4 `bash scripts/cargo-linux.sh test --locked --workspace`：440 项通过、2 项忽略；CLI 的 4 项 PTY 生命周期测试确认 Ctrl+C、Q 和终端挂断只退出控制台，只有后续交互确认才停止网关。
- `cargo fmt --all -- --check`、受影响 crate 的 `cargo clippy --locked -p bridge-desktop -p bridge-cli -p bridge-platform -p bridge-storage -- -D warnings -A dead_code` 与 `node scripts/check-rust-boundaries.cjs` 通过；边界检查覆盖 12 个 crate。
- `npm run verify-notes` 验证 590 篇笔记及 5 个归档封印；`npm run test:desktop` 通过 2525 项，9 项按平台跳过。
- `cargo check --target x86_64-linux-android -p bridge-platform` 未能检查到本模块：现有 `lib.rs` 无条件导出仅为 Linux/macOS/Windows 定义的 `verified_file::opened_file_path`，Android 缺少该定义。`non_windows_tests::unsupported_platform_fails_closed` 保留为非 Windows 单测，但本次未在非 Windows 目标执行。
