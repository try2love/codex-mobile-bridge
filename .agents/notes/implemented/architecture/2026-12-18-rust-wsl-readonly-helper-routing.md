# Agent Note: Rust WSL 只读 helper 路由

Status: implemented

## Problem

WSL 会话不能继续复用 Python 源码注入，也不能把 WSL 目标伪装成 SSH alias 或本机同 UUID。现有版本 5 `bridge-remote` 协议覆盖列表、历史、续页、详情、观察、诊断和精确停止；Rust transport 原先只会启动 SSH。若仅新增一个 `wsl.exe` 调用而不绑定登记身份，停止发行版、错误用户或错误 `CODEX_HOME` 都可能被路由到错误资料。

## Decision

`bridge-app` 增加独立 `WslRemoteLibraryFactory` 端口；`bridge-transport` 的版本 5 helper 实现新增 WSL target，保留 SSH 的 host-key、转发关闭和缓存摘要校验逻辑，不把两种目标合并为字符串 alias。WSL 每次 query 在启动 `wsl.exe --distribution <distro> --user <user> --exec ...` 前重新调用 `bridge-platform::running_distributions()`；目标不在成功清单、探测失败或非 Windows 平台时直接失败。helper 通过固定 `/bin/sh -c` 脚本的 positional arguments 接收 `CODEX_HOME` 和本地包 helper 的 WSL 挂载路径，`BRIDGE_HELPER_CACHE` 固定到目标用户的版本/摘要目录；不注入用户字符串到 shell 源码，不使用 `--install`、`--exec` 外的启动命令，也不回退本机或 SSH。

Gateway 独立保存的 `WslTargetRegistry` 只接受已核验格式的 `wsl:<32位摘要>`，按目标 ID 精确解析发行版、用户和 `CODEX_HOME`，未知/停用目标失败关闭。受保护的 `POST /api/clients {action:"scan-wsl"}` 只调用 `running_distributions()` 并返回正在运行的发行版名称；成功空值与运行态未知分别保留为空列表和 `503`。扫描不逐个启动发行版、不枚举 Linux 用户、不推断配置目录，也不创建候选登记。Web 随后要求用户显式选择发行版并填写 Linux 用户、已有绝对 `CODEX_HOME` 和显示名，再提交 `register-wsl`；该显式操作复查运行态、用 helper 对确切目录执行只读列表核验，成功后才保存为启用目标。目标开关使用 `{provider:"wsl:<id>",enabled:boolean}`：启用会再次验证运行态和目标列表，任一步失败都保持禁用；停用保留登记身份。验证调用与运行清单间仍存在停止竞态，不能把“扫描不启动”扩大成所有后续操作绝不启动。

`GET /api/clients` 返回本机 Desktop Codex entry 和可用时的 WSL `wsl-cli` 子入口，并补全前端所需的 `name`、`configured`、`selectable` 与状态字段。Desktop Codex 开关只管理 Gateway 接入，不退出 Codex；`codexEnabled` 写入 Rust profile，旧 profile 缺字段时默认启用。`wslManagementAvailable` 与每个 entry 的 `manageEnabled` 根据 loopback listener 决定；LAN 页面仍可看到已登记 WSL 的路由身份，但不会显示扫描按钮或启停控件。WSL 扫描、登记、启停及本机入口变更同时由 API 强制要求认证、CSRF 和 loopback 本机管理权限。`GET /api/sessions`、历史、timeline、detail、observe、poll 和只读事件按 `host=wsl:<id>` 选择 WSL helper；当前 writer 仅为已登记 WSL 会话声明精确 stop，不支持 send、审批、resume 或其他写入；未知目标不回退本机。停止时必须匹配已加载线程及精确活跃 turn，并由稳定私有回执阻止跨 helper 版本重放，细节见[WSL Codex 精确停止](../feature/2026-12-19-rust-wsl-codex-stop.md)。WSL 路由不会因 session UUID 与本机相同而回退本机。

本切片不扫描 WSL 用户/配置目录、不导入旧 Python registry、不提供 helper 首次部署/升级确认、不新增 WSL 会话创建、resume、send、审批、模型写入或账户写入。Windows 包当前仅含 Linux x86_64 helper；WSL ARM64 目标仍明确不可用。

## Alternatives considered

- 复用 `RemoteLibraryFactory::open(alias)` 并把 WSL 身份编码进 alias 可以少一个 trait，但会把 distro/user/home 变成可混淆字符串，无法保证 SSH 与 WSL 路由隔离。
- 让 Gateway 直接执行 `wsl.exe` 能少一层 adapter，但会把 helper 协议、进程生命周期和平台参数耦合进 HTTP handler；使用应用端口和 transport 适配器保持 Domain/API 不依赖进程实现。
- 只做一次运行发行版探测再复用结果能降低调用次数，但列表检查和后续 `wsl.exe -d` 并非原子操作；每个 helper query 重新预检，停止竞态仍以失败关闭处理。
- 在 WSL 中静默安装或复制 helper 可提高首次可用率，但缺少用户确认、来源/摘要审批和目标缓存回滚；沿用“缺失即不可用”，部署单独实现。
- 仅保持本机 Codex 永远启用可以避免配置写入，但应用管理在有 WSL 子入口时将多个环境放在同一入口列表，用户仍需独立开关本机接入；因此 profile 新增 `codexEnabled`，旧 profile 缺失时默认 `true`。单独创建 Client settings 文件会引入第二份小型 profile 状态，本次复用已原子保存的 Rust profile。

## Consequences

WSL 读取现在经过 typed v5 response 校验，并且拥有独立、稳定的 host scope；读取失败不会回落本机同 UUID 或调用 Python。唯一新增的写入是独立笔记约束的精确 stop；连接失败和 WSL 运行清单竞态都失败关闭。代价是必须由用户或后续受控导入先建立 WSL 目标登记，真实 Windows WSL helper 尚未通过打包 Gateway 端到端验收；运行清单和 `wsl -d` 的竞态仍可能让已启动调用失败，不能被描述为绝对防唤醒。

`cargo test --locked --offline -p bridge-gateway -p bridge-storage -p bridge-platform` 验证 75 个 Gateway API 单测、2 个 Gateway 生命周期集测、20 个 Storage 单测和 10 个 Platform 单测；覆盖运行清单成功空值/未知、桌面管理权限、精确身份登记、验证失败不写入、启停复核、旧 profile 默认启用和本机 Codex 状态持久化。对应 Clippy `--all-targets -D warnings`、Windows x64 MSVC `cargo check`、格式检查、14 个 Codex entries UI 单测与 Edge 合成页面 smoke（85 条断言，0 浏览器错误、0 未预期 API）通过；`npm run verify-notes` 通过 493 篇。未调用真实 `wsl.exe --distribution` 或 WSL Codex helper，故登记的 race 仍未做真实 Windows WSL 端到端验收。
