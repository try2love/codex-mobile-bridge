# Agent Note: Windows 原版账号页应用 Claude Desktop API

Status: implemented

## Problem

原版页面已能保存 Claude API 档案和查询正在使用的模型。档案更新后，Claude Desktop 仍读取自己的配置库。直接覆盖当前条目会破坏用户在原应用中保存的模型属性，也可能将一个实例的 API 写给另一个实例。

## Decision

Claude Code 的本机 CLI 接入使用[独立设置事务](2026-12-28-windows-claude-cli-profile-switch.md)，与此处的 Desktop 配置库共用短期票据和持久回执。

默认 Claude Desktop 的单次票据同时记录可核验的本机 CLI 目标。只有用户在原版账号卡勾选“同时应用到本机 CLI”并确认，宿主才在全局写门禁内核验来源、CLI 配置和空闲状态。独立实例、恢复操作、官方登录和其他客户端无此权限。桌面切换完成后，宿主按完成回执核对当前配置库摘要和唯一匹配的档案，按地址、认证方式、密钥和首个模型复用或新增 CLI 档案。CLI 已在使用相同配置时只验证原生认证状态。

原版账号命令读取已核验的 Claude 安装与配置目录。当前接入只有在唯一 deploymentMode 为 3p、唯一配置库及 appliedId 一致、条目和静态认证可核验时才导入，并按地址、认证方式、密钥和模型匹配现有档案。切换从原生库选中已导入条目，或先安全创建档案再最后发布选择。保留无关配置、原生扩展字段和官方登录。

每次切换使用短时请求票据绑定原始客户端实例、目录对象、配置摘要和档案修订。申请与替换前都核验所有可发现的 Claude Desktop 映像没有运行，并检查目录、配置与档案没有变化。多文件写入使用本机互斥锁、同目录暂存与原子替换，持久回执保存加密恢复材料。中断后重新读取状态并进入显式恢复路径，结果未知时不得自动重放。

Windows 直接查询目标映像目录项的长名和 8.3 别名。两者都参与候选匹配，候选的完整映像路径、创建时间和 SID 经过复核后才可判断进程身份。名称查询失败、进程枚举失败或身份未知时拒绝写入。

两份部署模式可能在写入途中暂时冲突。原版账号页在解析活动接入前先查询[持久回执](../architecture/2026-12-21-rust-account-switch-durable-receipts.md)。仅当原实例、原条目、目标条目和按发布顺序写入的文件前缀都能核对时，已有管理按钮提供“核对上次切换”。读取列表不会写入原生目录。确认后，短期票据只允许处理同一回执，完整目标只补齐完成状态，写入一部分时逆序恢复原文件并清理本次新建的条目。恢复中断可以再次核对。其他实例、外部修改和过期票据阻止处理。

## 当场审计

Windows 进程候选采用[只读进程身份快照](../architecture/2026-12-21-windows-codex-process-snapshot.md)的完整映像与代次核验。仅当目录项确实没有别名时只匹配长名。

[独立目录登记](../../implemented/feature/2026-12-23-rust-independent-client-profiles.md)、[私有档案](../../implemented/feature/2026-12-24-rust-tauri-codex-api-archive.md)、[Harness 应用](../../implemented/feature/2026-12-25-rust-tauri-harness-native-api.md)、[持久回执](../../implemented/architecture/2026-12-21-rust-account-switch-durable-receipts.md)分别负责作用域、档案版本、停止态核验和重复写入保护。[账号身份与会话历史](../../implemented/bug-fix/2026-11-02-claude-session-account-boundary.md)和[本地 CLI 同步](../../implemented/feature/2026-10-14-local-cli-account-sync.md)继续独立。Claude CLI 新建、原生窗口退出、WSL 与测试发布笔记另有目标。检索未见同目标的已拒绝提案。

## Alternatives considered

合并成一个回滚事务可以只报告一次成功或失败，但 CLI 拒绝认证会撤销已经核验的桌面选择。[原版同步约定](2026-10-14-local-cli-account-sync.md)要求保留此选择。两次写入使用独立编号和恢复材料，原界面分别显示桌面接入及 CLI 核验结果。

让下一次切换顺带处理上次中断能减少一个操作，但在仅有的已保存条目已被选中时没有可点的切换按钮。刷新时自动修复能消除部署模式冲突，但会使后台读取触发原生写入。

就地改写 appliedId 指向的文件只需一次替换，却会覆盖别的供应商和原生扩展。复用最近保存的档案可省去扫描，但无法发现原 App 切换了条目。自动退出和重启能省去手动步骤，当前运行中的 Claude Desktop 无法提供完整任务静止证明。

## Verification

Windows x64 的 `isolated_windows_claude_cli` 从原版桌面请求切换，在隔离用户目录用合成 Desktop 配置库、真实 Claude Code 和回环占位凭据验证两种认证方式。未勾选时 CLI 文件逐字节一致，重复选择相同接入时文件身份和档案数量保持一致。CLI 登记冲突和设置漂移在桌面写入前被拒绝，模拟原生认证结果不符时 CLI 恢复原文件，重新读取桌面仍为目标档案。原版面板用例验证取消、确认、独立结果显示和单次勾选。

Windows cargo test --locked -p bridge-desktop desktop::client_accounts::tests::windows_claude::original_account_commands -- --exact --nocapture 使用隔离安装与合成配置，通过原版账号命令验证导入、档案保存、切换、重开、原生模型和密钥回读、配置版本冲突、客户端运行时拒绝、并发提交、旧条目切回及独立实例隔离。测试核对原配置和未选条目的字节保留、活动元数据字段保留、UI 响应不含路径和密钥，并验证多重链接与重复配置根 fail closed。Windows 集成测试覆盖无短路径许可的安装映像仍能列出并核验 Claude 进程。

Windows 的 `recover_interrupted_switch` 在隔离子进程写入新条目、索引、第三方选择文件和官方选择文件后分别退出，并在逆序恢复第一份文件后再次退出。重开核验字节、条目数、恢复材料清理和回执终态。外部改写旧条目时，恢复在修改任何选择文件前拒绝。原版账号面板测试覆盖取消、重复点击、恢复后原操作回显和 Web 隔离。真实 Claude Desktop 与第三方 API 的运行验收仍待执行。

## Consequences

原版账号页可管理 Windows Claude Desktop 的静态 API 档案并应用配置库条目，同时继续保护官方登录、其他供应商和原生字段。多文件切换引入 SQLite 回执和加密恢复记录，需在下次读取时核验未完成操作。安装清单无法证明所有被重命名或不可发现的副本。
