# Agent Note: Rust SSH 单条命令终端

Status: implemented

## Problem

原版命令面板的远端 `mode=command` 需要有界输出、独立退出码、命令 UUID 回执和停止进程组。SSH 交互终端只提供持续 Shell，不能保持这些单条命令语义；只迁移 PTY 会留下依赖 Python 的终端消费者。

## Decision

沿用已登记 HostId、登录 owner、线程、显式 project/home 和 CSRF 边界。命令通过摘要核验的助手独立终端通道执行；新助手只接受修订 16，不协商旧修订。每条命令持有一个通道，助手重新核验线程来源、provider、cwd 和目录身份，关闭 stdin 后回收命令及其受管进程组。

本机命令执行器位于 providers，Gateway 和助手共用输出、超时和清理机制。登录和主机登记由 Gateway 核验，不下沉到 providers。远端 PTY 与命令句柄共享容量和 UUID 墓碑；相同 UUID 只有命令摘要、目录和主机登记全部一致时才能返回已有结果，未知打开不重试。停止命令在同一管道获得最终输出与退出状态，连接丢失后明确标记结果未确认。原版 CommandTerminalPanel 保持原请求和轮询语义。

后台轮询和停止请求共用管道锁；取游标、收回执与更新输出属于同一个临界区。停止响应按浏览器已读游标截取，避免完整输出再次追加到原版面板。执行器不导入 Gateway 或 HTTP；调用者提供仍有效的授权检查，释放执行器也触发取消。

本机命令沿用原有 `SHELL` 选择，Windows 继续使用 `COMSPEC`。SSH 执行器单独固定为目标用户经系统核验的登录 Shell，元数据与实际执行保持一致；浏览器不能提供可执行文件或 Shell 路径。

## Existing decisions reviewed

- [命令终端](../../implemented/architecture/2026-12-24-rust-gateway-command-terminal.md)部分重叠，共用执行器与回执，原本机路径继续保留。
- [SSH 交互终端](../../implemented/feature/2026-12-29-rust-ssh-workbench-terminal.md)部分重叠，共用授权、通道、输出与清理；持久 Shell 不取代单条命令。
- [SSH 只读助手](../../implemented/architecture/2026-12-23-rust-linux-cli-ssh-readonly-helper.md)继续限制历史入口，命令只能从本机管理入口显式授权。
- [桌面命令宿主](../../implemented/architecture/2026-12-20-rust-desktop-command-host.md)继续禁止 Tauri 运行 Gateway。无完全吸收或需归档的既有决定。
- [保持原生启动链的迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)覆盖整体退役，本篇只承接 SSH 单条命令。已否决的[桌面 SSH 等待提案](../../rejected/architecture/2026-12-20-rust-desktop-ssh-readonly-boundary.md)不约束 Linux 管理页的显式终端，其 Tauri 只读通道禁止任意命令的限制继续成立。

## Alternatives considered

复用交互终端并发送命令字符串能减少协议字段，但 Shell 初始化、控制序列和持续目录会使命令退出码、停止范围及重复回执无法保持原语义，因此使用独立命令任务。保留 Python 加载器能直接复用旧功能，但延续了解释器和源码注入依赖，不能完成运行链迁移。复制 Gateway 执行器到助手可以避免移动文件，却会让输出边界和进程回收规则分叉，因此抽取共用实现。

## Testing

- `cargo test --locked -p bridge-providers terminals::command` 的共享执行器在 Windows 和 Debian 运行，覆盖重复回执、输出上限、UTF-8 分片、退出后读取、停止和进程组回收。Unix 专属进程组用例只在 Debian 运行。
- Gateway 的 `remote_terminal` 覆盖已保存主机、登录、CSRF、命令摘要、目录与模式隔离、停止游标、注销和禁用。未确认打开的停服及主机撤销同时覆盖 PTY 和 command，重复 UUID 不会启动第二个任务。
- Debian `bridge-remote --test terminal` 的三个命令用例覆盖 project、目标用户 home、stdout/stderr、Unicode 游标、退出码、第二次启动拒绝、停止、stdin 关闭和线程来源改变时的进程组回收。
- 显式运行的 OpenSSH 回环用例使用生产 `Remote::terminal_channel`、临时密钥、固定主机密钥和隔离历史；在 PTY 验证之外，核对真实命令输出、退出码，以及停止、正常关闭和丢弃 SSH 连接时回收忽略 HUP 的后台进程。
- Windows x64 原生 OpenSSH 9.5p2 到 Debian x64 WSL 的专项通过，与 Linux 共用命令断言，核验 Unicode、stderr、退出码以及停止、正常关闭和断线后的后台进程回收。入口、主机密钥与临时密钥隔离见[交互终端验收](2026-12-29-rust-ssh-workbench-terminal.md)。
- `tests/browser/ssh-terminal.config.cjs` 的 Chromium/WebKit 宽窄屏共 8 项通过，包含 4 项原版命令面板用例，验证发送、变化订阅、轮询及停止后不重复显示已读输出。浏览器使用合成远端通道，真实 SSH 另行验证。原版终端的 Node 回归 66 项通过。
- 工作区全量、候选包与运行时残留结果集中在[迁移审计](../process/2026-12-19-python-runtime-residual-audit.md)，不把浏览器、协议、SSH 回环和跨物理主机验收合并计数。

## Consequences

Linux CLI 的远端命令面板由 Rust 执行器和类型化助手承接，无需 Python 源码加载器。每条命令持有独立 SSH 管道和受管进程组，输出与 30 分钟运行上限保持有界；代价是额外连接和回执存储，最多保留本次服务的 4096 个远端终端编号。providers 的取消和进程组依赖限于这条共用运行链，不导入 Tauri、Gateway 或 HTTP。

升级助手需显式部署新摘要，旧修订不提供回退。真实跨物理主机、其他目标架构与正式签名安装继续单独验收。此功能不等于 Hosted Desktop、账号维护、其他平台操作和旧发行链已经退役。
