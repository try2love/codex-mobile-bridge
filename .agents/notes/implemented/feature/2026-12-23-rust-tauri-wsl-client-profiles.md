# Agent Note: 原版客户端表单通过 Rust 助手登记 WSL 配置

Status: implemented

## Problem

原版桌面用客户端表单手动选择 WSL 用户和配置目录。Rust 能读取已登记 Codex 目标，但没有从此表单登记的入口，Claude 也没有独立的登记。旧 Python 探测把配置路径拼进脚本。用正常会话列表代替目录核验会初始化游标和写入回执，且无法验证当前 Linux 用户。

## Decision

Windows x64 的 Tauri 包通过随包携带的 Linux x64 Rust helper 为 Codex 和 Claude 提供 WSL 登记。登记请求先使用版本化标准流握手，再核对发行版内的 Linux 用户、目录对象、所有者、权限和 provider 标志。登记不会打开会话存储、创建写入回执、读取登录文件或启动 CLI。Windows 映射路径只用于核对已登记目录，不能通过 UNC 元数据访问唤醒发行版。

Rust 资料锁保存已核验的发行版、用户和规范配置目录。Codex 复用目标表，Claude 使用独立的 claude-wsl-entries.json 命名空间。原版 WslAccountsPanel 通过已登记入口读取脱敏账号摘要，写入绑定 storeRevision、原生文件身份和全局 Tauri 写门禁。账号模型目录只在用户点击后请求，查询在目标发行版内完成，响应只保留模型展示字段，模型缓存按 provider、入口、账号和模型身份隔离。

Linux helper 的账号事务同时锁住配置目录、私有账号目录和原有 lock 文件，从而兼容旧客户端的锁协议。保存、改名和删除使用版本比较和原子替换。账号切换先保存原生文件快照，再以 pendingSwitch.before 与 pendingSwitch.after 记录每个文件摘要。写入前后复核目录、文件和账号身份。部分写失败只恢复仍匹配本次 after 摘要的文件，外部改动会留下恢复记录并阻止覆盖。恢复只能由用户显式选择 native，未确认的写入结果不会自动重放。

原版面板沿用[显式导入与单独切换](2026-10-25-wsl-account-management.md)。Codex 只列出默认 Desktop 私有 API 档案。Claude 还要求当前[桌面配置库](2026-12-25-rust-tauri-claude-native-api.md)唯一匹配所选档案。宿主把来源修订、活动配置摘要、目标登记和目标账号版本绑定到选择。提交时重新读取来源，将密钥经已核验的标准流传入保存事务。导入只新增一份接入，切换仍需用户另外确认。

Codex 的内置 openai provider 使用 openai_base_url，不创建保留 ID 的 model_providers.openai 表。自定义 provider 保留原 provider ID，但切换时清除旧的静态认证头和 bearer 字段。Claude 按 x-api-key 或 bearer 选择环境变量，切换会清理另一种认证方式。原始凭据和配置始终留在发行版内，公开响应不包含密钥、认证文件正文或带凭据的地址。

## 关联决策

[手动表单](../../implemented/feature/2026-11-11-manual-wsl-client-registration.md)定义原有输入和目录归属，[本机独立配置](../../implemented/feature/2026-12-23-rust-independent-client-profiles.md)处理 Windows 本机目录。[目标身份](../../implemented/architecture/2026-12-18-rust-wsl-target-registry.md)、[助手调用](../../implemented/architecture/2026-12-18-rust-wsl-readonly-helper-routing.md)、[显式旧登记导入](../../implemented/architecture/2026-12-21-rust-wsl-legacy-target-import.md)和[环境列表](../../implemented/feature/2026-12-21-rust-tauri-wsl-cli-environment-discovery.md)继续约束身份、运行态与只读范围。账号切换、会话发送和 SSH 首次部署各自保留原有权限与确认规则。

## Alternatives considered

将密钥交给原版表单能直接复用保存按钮，却使页面脚本接触本机已保存的凭据。面板只接收名称、来源、编号和本次选择的身份摘要。

沿用列表查询可以复用现成协议，却会读取与登记无关的会话，还不能区分空目录和已有配置。通过 UNC 打开目录可以少一次助手调用，却可能唤醒已停止的发行版，也无法核实当前 UID。复用 Codex 表存放 Claude 能减少文件，但会使 Claude 目录进入 Codex 的会话和发送路由。

直接从 Windows 访问模型可以复用桌面网络连接，但 WSL 的回环地址指向目标环境，且这样会要求将用户私有凭据传回 Windows。复制解析器可以缩小初次修改范围，但模型筛选、推理能力和重定向策略需要维护两个版本。

## Consequences

WSL Codex 和 Claude 可沿用原版客户端表单登记、保存 API 接入、查询模型并在配置安全时显式切换。旧客户端和 Rust helper 共享 lock 文件，降低并发写入风险。恢复记录让中断后的状态可审计，外部修改不会被覆盖。

切换仍依赖 Linux /proc 进程身份和当前用户权限。日常 Debian 环境中的 systemd user 进程无法由当前 helper 完整读取时，状态会显示为 Unknown 并阻止切换。隔离 user namespace 可以验证冷切换和恢复路径，但不能替代真实 Windows WSL 进程验收。WSL ARM64、官方登录、系统钥匙串、受管 provider 和真实 CC Switch/Magpie owner 仍按原工具处理。

## Verification

- bash scripts/cargo-linux.sh test --locked -p bridge-remote -p bridge-model-catalog -p bridge-storage -p bridge-transport --no-fail-fast 通过 136 项相关 Rust 测试。
- node --test tests/wsl-accounts-ui.test.cjs tests/rust-tauri-original-ui.test.cjs 通过 40 项原版界面和 WSL 账号回归。
- Debian 隔离 helper smoke 通过 Codex bearer、Claude x-api-key、Claude bearer 的登记、版本冲突、模型认证头、模型筛选、冷切换和逐字节恢复。Codex 额外通过原生 codex login status 与重定向拒绝检查。
- Rust 切换夹具覆盖旧 lock 文件、保留自定义 provider、openai 保留 provider、部分写失败、外部修改和只恢复原生配置。
- Windows Rust workspace 672 项测试和前端回归 2,476 项测试通过。预览 ZIP、6 个安装载荷、候选清单和安装事务 20261224-102810-929 的摘要一致。
- Windows x64 通过 `packaged_wsl_registration_and_account_list_use_the_original_desktop_actions` 联调 Debian 隔离目录和随包助手。Codex 导入验证来源修订冲突、跨类型编号、重复提交、目标替换、目录 0700、文件 0600 及原生认证与配置文件未创建。Claude 来源由 Windows 隔离配置库夹具验证唯一匹配、跨目录与配置漂移。
