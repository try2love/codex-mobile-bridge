# Agent Note: Tauri 本机 Codex 新建会话

Status: implemented

## 问题

本机 App、CLI 与远端 CLI 使用不同的项目和来源。客户端直接传入工作目录会绕过目录登记。Codex 守护进程有时会把第一个连接者的 originator 用在后续新建线程上，导致另一类线程出现在错误的索引里。

## 决定

- `codexSessionCreate` 接受请求 UUID 和可选的[创建模型选择](2026-11-04-shared-creation-model-selection.md)。`codexSessionCreationModels` 从已核验的原生执行者读取目录。旧版仅传 `id` 时沿用原生默认值和原回执摘要。
- 只通过 `LocalRuntime::connect_existing` 复用已存在且完成 Codex home、socket peer、daemon 进程身份核验的 owner，不启动 Codex daemon、Gateway、Bridge 管理 IPC 或 Python。
- App 的工作目录取自受信的 Codex 主目录。[本机 CLI](2026-10-14-cli-session-creation.md) 的 `codexCliCreation` 通过 `projects`、`models`、`create` 依次读取历史中的已知项目、取得项目模型目录并提交选择。项目键绑定当前进程、主目录与目录对象。两条路径共用写门禁，创建前重新核对模型目录和项目身份。`thread/start` 指定持久线程，CLI 另带 `threadSource: cli`。空标题沿用原 section，显式标题只命名一次。完成前回读同一线程、接入、目录、空历史与索引来源。
- `Journal` 的创建回执绑定请求意图和 owner runtime 摘要；未发送失败释放 pending，已创建请求可安全重放读取结果，unknown 保留未确认状态且不会自动重试。
- [受管 SSH](../architecture/2026-12-21-tauri-managed-ssh-helper.md) 和 WSL 使用 `codexRemoteCreation`、`codexWslCreation`。原版桌面经适配器提供命令，页面沿用[原界面约束](../simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)。桌面验收调用命令处理器。可见的新建表单位于 Linux 网关工作台。

## 验证

- Rust 单测覆盖 null、空 UUID、非法类型、未知字段和伪造 cwd 的 fail-closed 行为。
- Windows x64 在隔离的 CC Switch 和 Magpie 配置下运行 `isolated_windows_provider_catalogs_through_account_commands`，覆盖两种连接顺序、目录失效、空聊天和回执。`packaged_cli_creation_survives_helper_exit_and_checks_target` 使用 v8 助手在 Debian WSL 和回环 OpenSSH 上核验跨进程回读、空历史、同一请求重复提交、过期选择、跨目标项目键和撤销登记。

## 后果与边界

项目键随本机进程更换而失效，需重新读取可选项目。远端助手跨进程复用目标私有的键和回执。缺少可核验的运行时或项目身份时终止创建。跨物理主机和其他平台的原生兼容性仍待验收。

## 备选方案

- 启动独立 Codex/stdio daemon 创建：拒绝，会违反桌面只复用现有 owner 且退出即整体退出的边界。
- 从网页直接提交 cwd：拒绝，路径可能越界或切换到未核验工作区。
