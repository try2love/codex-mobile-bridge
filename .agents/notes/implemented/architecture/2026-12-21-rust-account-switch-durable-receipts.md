# Agent Note: Rust 账号切换持久回执状态机

Status: implemented

## Problem

Python `Accounts.switch` 在停止或写配置之前先将请求 UUID 与目标账号持久化到 `requests.json`，并以 `rollback.json`、阶段状态和 `interrupted` 恢复阻止重复切换。`LocalCliSync.switch_live_api` 是独立路径：它先写 `authUnknown` 与请求回执，只发送一次 `account/login/start`，后续只用同一个 request 做只读核对；传输失败不能据此重放。Rust 当前已有旧 ChatGPT 凭据读取与 Windows 进程身份快照，但没有账号事务专用的原子预约；把全部生命周期改写进 Tauri 后端之前，重复请求或崩溃恢复不能依赖内存状态。

## Decision

`bridge-storage::AccountSwitchJournal` 在现有私有 `receipts.sqlite` 中以 SQLite `IMMEDIATE` 事务持久化一个账号切换回执。回执绑定非空 request UUID、32 位旧账号 ID、调用方提供的当前配置/owner 指纹和目标凭据指纹；上层约定以 SHA-256 生成两项 32 字节指纹，本模块只绑定并存储其值，不存认证文件、token、配置正文、路径或进程细节。

第一次 `reserve` 才返回 `Reserved`。重复 UUID 必须逐项匹配相同目标和两个指纹，否则失败关闭；匹配时返回原阶段，永不再次授权派发。`advance` 以 request、目标、两个指纹和预期阶段作 compare-and-swap；并发阶段变化、未知阶段或非法跳转都会拒绝。

运行中切换经过 `reserved → preflighted → stopping → applying → starting → verifying → complete`。已核验停止的客户端可从 preflighted 直接进入 applying，原地回读时从 applying 直接进入 verifying。预变更失败进入 failed。进入 stopping 后的断线或进程状态不确定只能记录 interrupted，随后只允许显式进入 restoring。恢复核验后进入 restored。终态 complete、restored、failed 不可继续变更。

`unresolved()` 是最小恢复查询接口：只投影 `request_id`、`target_id` 和 `phase`，只返回 `reserved`、`preflighted`、`stopping`、`applying`、`starting`、`verifying`、`restoring`、`interrupted`，永远不返回 source/target fingerprint、凭据、配置或回滚内容。`has_unresolved()` 只返回是否存在上述非终态回执，供生命周期协调器在执行恢复或发起新操作前快速拒绝；`complete`、`restored`、`failed` 均不计入 unresolved。未知或损坏阶段使两个查询都返回错误，不会被当成“无待处理切换”。

调用方先核验真实 owner、任务与配置归属。[Windows Harness 原生 API](../feature/2026-12-25-rust-tauri-harness-native-api.md)在应用配置前预约，未知结果只回读。[Claude Desktop 原生 API](../feature/2026-12-25-rust-tauri-claude-native-api.md)跨多个文件，另表按请求 ID 保存 Windows DPAPI 密封的恢复材料，转入终态与清理恢复材料共用事务。账号页只持有与未完成请求绑定的一次性票据。Codex 运行时仍须单独核验任务、队列和外部控制器，CC Switch、Magpie 及未知状态在预约前拒绝。CLI API-key 的一次性登录和 authUnknown 核对另有契约。

`rust/desktop/src/account_switch.rs` 仅在 `#[cfg(test)]` 下编译，以纯 typed policy gate 表达后续调用方必须满足的证据组合：完整 `RuntimeOwnerIdentity` 双读相等且通过验证、profile 双读相等并为原生 ChatGPT 官方 `openai` profile、明确且稳定的 Codex 配置归属/摘要、明确属于 Bridge 私有档案且绑定同一 owner home/profile 的 ChatGPT 目标、两轮相同且完整的 idle inventory，并逐项要求会话状态、pending requests、active flags、turns、后台终端和 goal 均已明确。CC Switch、Magpie、外部/未知归属、owner/profile/配置/目标绑定变化、未决任务及未知状态均拒绝。这里的 `Preflighted` 只表示合成 policy fixture 的结果；它不是生产读取器可构造的授权凭据，也没有调用 `observe_idle_runtime`、账号写入 UI、生产策略调用方或 `AccountSwitchJournal::reserve`。Tauri 账号列表仅调用旧凭据 reader 并投影 `verified`/`unavailable` 状态，详见[只读核验旧保存凭据结构](../feature/2026-12-21-rust-tauri-saved-credential-status.md)；账号页 `canSwitch:false` 保持不变。

## Existing decisions reviewed

Windows Codex 在正常退出请求前进入 stopping，确认原进程退出后进入 applying。若中断时仍停在 stopping，须核验原生服务离线及原文件指纹，才可显式恢复。见[共享服务正常退出](../feature/2026-12-28-windows-codex-account-drain.md)。

- [Tauri 只读展示旧账号档案元数据](../feature/2026-12-20-rust-tauri-readonly-account-archive.md)：账号列表继续只读；档案凭据状态只显示 reader 投影，不启用写操作。
- [Rust 只读读取旧版 ChatGPT 保存凭据](../feature/2026-12-20-rust-storage-saved-chatgpt-credential-reader.md)：该读取器只验证一个精确档案；本篇只增加后续事务的不可重放账本，不消费或输出 `auth_json`。
- [Windows Codex 只读进程身份快照](2026-12-21-windows-codex-process-snapshot.md)：PID/创建时间/映像/SID 核验只证明进程身份，空扫描也必须来自完整成功枚举；它不证明任务静止或配置未被外部工具管理。
- [Rust Codex 活动身份只读快照](../feature/2026-12-19-rust-codex-account-identity-snapshot.md)：活动 provider/profile 来自当前 app-server；CC Switch/Magpie 仅作活动身份只读展示，不探测或接管外部工具。本回执不能据此推断其 owner 或授权改写配置。
- [Tauri 桌面仅作本机命令宿主](2026-12-20-rust-desktop-command-host.md)：回执不创建 HTTP 路由、Bridge IPC 或额外进程。
- [共享 Codex 运行时生命周期](2026-11-08-codex-shared-runtime-data-deletion.md)：账号切换仍需与相同 `CODEX_HOME` 的写入/生命周期串行化；SQLite 请求回执不是该 owner 锁，也不能替代它。

## Alternatives considered

继续使用 `requests.json` 与独立阶段 JSON 最贴近旧 Python 并可保存扩展数据，但跨文件更新容易在崩溃时留下不一致账本，也没有原子唯一请求预约，因此不作为新 Rust 状态源。把账号阶段并入通用会话 `receipts` 表可少一个 schema 名称，但会混合 session 发送与账号生命周期语义；使用同一 SQLite 文件中的独立表，保留数据库级原子事务而隔离领域状态。一次性完成 Tauri 全部切换与生命周期更快提供用户界面，但现有资料尚不能证明 CC Switch/未知 provider 所有权、所有任务空闲、正常桌面退出和跨文件回滚，拒绝在未建立这些证明前暴露写入操作。

## Consequences

Rust 账号事务现在具备一个可持久化、UUID 幂等且未知结果不可重放的阶段账本，可在下一切片与 Windows 进程核验、任务审计及回滚协调组合。摘要不泄露凭据正文，失败状态保留可审计的请求归属。代价是这还不是账号切换功能：没有 Tauri 命令、UI 或真实 Codex 写路径，也未证明 CC Switch/Magpie 实机兼容；活动任务、外部 provider 和 owner 不确定仍必须由上层拒绝。

新增的测试专用 policy gate 只验证拒绝规则和合成证据组合，不补齐真实的 owner/profile/配置适配器；它不能为客户端产生真实 idle proof、不能推进回执阶段，也不改变账号页的只读能力。

## Verification

- Windows `cargo test --locked -p bridge-storage`：50 项通过，包含 unresolved 投影对 active/interrupted/restoring 与 complete/restored/failed 终态的覆盖，以及数据库中未知阶段 fail-closed；此前测试仍覆盖唯一预约并发、重复 UUID 冲突、指纹绑定、合法/非法阶段跳转和重开持久性。
- WSL Linux ext4 `cargo-linux.sh test --locked -p bridge-storage`：54 项通过；这是定向存储 crate 测试，不代表完整 workspace 或原生 Linux 平台验收。
- `cargo fmt --package bridge-storage -- --check`、`cargo clippy --locked -p bridge-storage -- -D warnings -A dead_code` 与 `node scripts/check-rust-boundaries.cjs`：均通过，边界检查覆盖 12 个包；最终 `npm run verify-notes` 验证 593 篇笔记。
- 本轮 Windows 定向检查中，`cargo test --locked -p bridge-desktop account_switch::tests` 为 5 项通过；profile drift、目标 home/profile 错配以及 owner、配置、idle inventory 变化均由这 5 个合成测试覆盖。`cargo clippy --locked -p bridge-desktop --tests -- -D warnings`、`cargo fmt --package bridge-desktop -- --check`、`node scripts/check-rust-boundaries.cjs` 和 `npm run verify-notes` 通过。账号切片不连接 Codex app-server、访问 CC Switch/Magpie、读取或修改真实账号/配置，也不预约 journal。
- 全部夹具使用临时目录、合成 UUID/哈希和 SQLite；没有读取真实用户凭据、连接 app-server、修改 Codex 配置或操作进程。
- 停止态应用由 Windows 原版账号命令的隔离测试核验，覆盖操作后重开、替换后回执中断、并发与进程冲突。Codex 运行中切换与 macOS 原生验收仍待验证。
