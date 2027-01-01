# Agent Note: Rust SSH 工作台交互终端

Status: implemented

## Problem

原版工作台支持 SSH 会话的交互终端，旧实现向目标发送 Python 源码。原 Rust Linux CLI 只运行本机 PTY，远端会话请求被拒绝，旧终端消费者因此不能退役。终端允许执行命令，不能把远端只读历史接入直接当作终端授权，也不能由网页提交 SSH 别名或项目路径。

## Decision

原版页面继续请求已登记 HostId 的终端。仅 Linux CLI 的本机管理入口、有效登录与 CSRF 可以显式打开 SSH 终端。Gateway 从本机 Codex SSH 登记解析别名，工厂调用同一份摘要核验的 Linux Rust 助手，独立 `--terminal` stdio 模式先完成修订 16 握手。双方拒绝其他修订，不协商旧格式。历史模式不接受终端操作。桌面继续只提供本机 Tauri 命令，不启动 Gateway。

助手从自身 Codex 索引取得 CLI/IDE 会话的来源、provider 和 cwd，拒绝 Desktop 及错误会话；网页不提供这些字段。打开前重新核验，终端绑定登录、主机登记、线程、终端 UUID、目录选择和助手进程。project 与 home 由目标机解析，home 不使用 Gateway 主目录。输入、尺寸和补全沿用有界格式及输入 UUID 回执；补全限制在初始目录内。只读结果不激活 AI 会话。

一次终端连接只持有一个 shell。断线、过期帧、部分回复、身份改变与未知输入结果终结连接，不重新连接或重放。助手 stdin 关闭时清理会话进程树；Gateway 退出、禁用入口及注销关闭持有的 SSH 管道。浏览器暂时关闭或控制台分离不关闭已授权终端，显式关闭和服务停止仍会回收。

Gateway 等待读取管道结束后，发送输入前再次核验登录、主机登记和关闭状态。未确认的打开保留 UUID 墓碑；停服取消仍在打开的管道，不能因重新启用入口而重放该次打开。浏览器 WebSocket 只重接同一个 Gateway 终端句柄，不重建 SSH shell。

## Existing decisions reviewed

- [本机 PTY](../../implemented/feature/2026-12-28-rust-linux-workbench-pty.md)与本决定部分重叠，沿用输出游标、输入回执、登录和进程组清理，不改变本机路径。
- [SSH 助手](../../implemented/architecture/2026-12-23-rust-linux-cli-ssh-readonly-helper.md)约束摘要部署及只读历史；本决定新增独立、显式授权的终端通道，历史请求不能取得此权限。
- [命令终端](../../implemented/architecture/2026-12-24-rust-gateway-command-terminal.md)仍负责单条命令回执，不用持久 shell 模拟该接口。
- [显式 home 终端](../../implemented/feature/2026-12-08-explicit-home-terminal.md)继续要求用户选择 home。
- [桌面命令宿主](../../implemented/architecture/2026-12-20-rust-desktop-command-host.md)不被替代。无完全吸收或需归档的既有决定。

## Alternatives considered

复用远端 Python 加载器可保留全部终端，但会继续依赖解释器和源码注入，不能完成 Rust 运行链迁移。直接启动 `ssh -t` 可获得远端终端，却缺少原版浏览器所需的结构化输出游标、尺寸和输入回执，并绕过已核验助手的协议身份，因此使用独立的助手终端模式。单条命令回退有自己的适用范围，但不满足持久目录、交互程序及原生终端输入。

## Testing

- Windows 与 Debian 的 `cargo test --locked -p bridge-transport terminal` 各 3 项通过，覆盖修订拒绝、唯一线程、请求 ID、未知字段、历史操作及超限帧拒绝。
- Debian 的 Gateway 终端筛选共 10 项通过，其中 SSH 3 项覆盖已保存 HostId、登录隔离、CSRF、禁止路径和别名注入、幂等打开、重复输入、注销、撤销登记、禁用及未确认打开的停服清理。计数不重复累计本机 PTY 的自测子进程。
- `bridge-remote --test terminal` 的原生助手 2 项通过，覆盖真实 PTY、输入回执、尺寸、补全、来源变化、旧协议与 stdin 清理。
- `cargo test --locked -p bridge-remote --test terminal ssh::terminal_real_ssh_loopback_preserves_receipts_and_cleans_up -- --ignored --exact --nocapture` 在 Debian x64 通过。独立 sshd 仅监听随机回环端口，临时客户端密钥和固定主机密钥隔离，生产 `Remote::terminal_channel` 连接摘要核验的本轮助手。核对重复输入仅写一次、93×29 尺寸、项目内补全、正常关闭和直接丢弃 SSH 连接时回收忽略 HUP 的后台任务；进程判断同时核验启动身份，已退出连接拒绝后续读取。
- `scripts/smoke-rust-windows-ssh.ps1` 在 Windows x64 与 Debian x64 WSL 通过。Windows 测试直接启动系统 OpenSSH 9.5p2，先核对错误主机密钥被拒绝，再对修订 16 的助手运行与 Linux 相同的 PTY、命令及进程回收断言。SSH 配置仅在测试构建注入，临时密钥保存于 Windows 私有文件并限制为当前用户 ACL；没有修改用户 SSH 配置或引入包装进程。进程状态按 PID 和启动代次核验，读取错误不能作为进程已退出的证据。此结果只证明 Windows 发起端到同机 Debian 的真实 SSH 传输。
- `tests/browser/ssh-terminal.config.cjs` 在 Windows 浏览器连接 Debian Gateway，Chromium 与 WebKit 的 1280、390 宽度分批共 4 项通过。使用原版终端资源和合成远端通道，宽屏验证 WebSocket、错误 CSRF 和浏览器传输重接，窄屏验证无 WebSocket 的轮询；两者均验证原 UUID、输入显示和显式关闭。服务退出断言仅打开一个 shell 且已回收。此证据与真实 SSH 回环分开，不等同于跨物理主机浏览器验收。

## Consequences

Linux CLI 的 SSH 交互终端使用 Rust 助手和原版网页，不再经过 Python 源码加载器。代价是每个终端持有独立 SSH 管道和远端 shell，升级需要先按既有显式流程部署新摘要；旧修订不提供回退。SSH 用户的登录 shell 与初始化脚本可能延迟或主动退出，读取失败明确显示未确认状态，不能换成 Gateway 本机终端。

跨物理主机、ARM64、macOS 目标及真实用户客户端仍需独立验收。Windows 发起端的回环验收不向 Tauri 新增终端入口。`bridge-remote` 到 platform/providers 的 Linux 依赖仅用于原生终端与共用回执，18 包边界检查通过，没有把 Tauri、HTTP 或 Python 引入领域层。此功能完成不代表 Hosted Desktop、其余平台操作和旧发行链已迁移。
