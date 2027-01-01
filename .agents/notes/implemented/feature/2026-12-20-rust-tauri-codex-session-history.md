# Agent Note: Tauri 桌面显式读取本机 Codex 会话历史

Status: implemented

## Problem

Tauri 概览已经能从本机 Codex SQLite 索引列出会话，但点击列表项不会查看保存的对话。把读取转回 Gateway HTTP 会重新引入用户已移除的桌面服务；由网页提供路径或直接扫描任意 JSONL 又会绕过会话索引与 rollout 路径校验。

## Decision

`bridge-desktop` 提供 `codexHistory` Tauri 命令，参数严格限制为会话 UUID、历史游标和页大小。命令从配置选定的 `CODEX_HOME` 重新读取索引，仅通过 `bridge-codex` 对索引归属的 rollout 执行只读分页，不接受浏览器指定文件、目录、provider 或 cwd，不连接或唤醒 Codex daemon，也不恢复、发送、审批或停止会话。

每个桌面进程持有独立随机历史游标密钥；最多四项历史读取并发执行，队列满时拒绝请求。命令限制 UUID、游标长度与格式以及 1–100 的页大小。游标失效时由历史读取器返回重置后的最近页。UI 每次只请求 20 行，仅在用户显式点击单个会话的“查看历史”时读取；“更早”沿用返回游标，失败可用相同游标显式重试。页面只显示字符串正文，验证响应会话 ID 与请求一致，并以 `textContent` 渲染，不解析 HTML 或 Markdown。收起、重读和页面代际变化会丢弃迟到响应。

该能力仍由 Tauri 本机命令直接提供；它不建立 Bridge Gateway、HTTP listener、命名管道或 Unix socket。桌面窗口退出仍结束整个 Tauri 程序，Linux `bridge-cli` 是唯一可在交互控制台退出后继续运行 Gateway 的入口，详见[Tauri 桌面命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)及[CLI 服务生命周期决定](../architecture/2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)。本机列表由[会话索引发现记录](2026-12-20-rust-tauri-local-session-discovery.md)承接。

## Alternatives considered

通过桌面 Gateway HTTP 读取可以复用旧工作台契约，但会恢复桌面 Gateway 和其生命周期；由 UI 直接选择或读取 rollout 路径会绕过 SQLite 索引的线程归属与路径检查。概览刷新时自动读取全部历史可以减少一次点击，但会在用户没有打开会话时增加磁盘 I/O，因此采用逐会话显式读取。

## Consequences

桌面可在没有 Bridge Gateway 或 Codex daemon 的情况下读取已保存的本机对话，并保留会话索引、路径和线程身份边界。游标只在当前桌面进程内有效，应用重启后会回到最近页；当前面板只展示文本正文，不呈现图片附件、结构化工具活动或完整详情块，也不提供任何会话写操作。

## Verification

合成 SQLite/JSONL 测试覆盖线程索引范围、前后页、过期游标重置、非法 UUID/路径/页大小/长游标拒绝和四槽并发上限。Node UI 回归覆盖默认不读取、按行路由、分页、纯文本呈现、失败重试及旧请求丢弃。WSL ext4 `cargo test --offline --locked --workspace` 为 355 项通过、1 项忽略；`cargo fmt --all -- --check`、11 crate 边界检查和 551 篇 Notes 检查通过，定向 UI 回归 9 项通过。Desktop Clippy 使用 `-D warnings -A dead_code -A clippy::collapsible_if` 通过；全 Workspace 严格 Clippy 仍被既有 WSL 枚举 dead-code 及 `bridge-codex/catalog.rs` 嵌套 `if` lint 阻断。

Windows x64 `npm run build:windows:rust` 生成并安装 0.1.0 预览包；安装版首页显示“桌面版不运行 Gateway 服务”，会话读取按钮仍未点击。按另一个既有请求尝试 `codexCatalog` 时，连接现有 Codex control socket 以 Winsock `10061` 失败；没有成功核验当前 provider 或读取模型目录，也没有启动 daemon、写入配置或读取会话正文。标题栏关闭后目标 EXE 进程消失，再次启动可见主窗口；运行的桌面进程没有 TCP listener 或安装目录内的伴随服务。事务及摘要见[Windows 无 Gateway 预览验收](../process/2026-12-20-windows-rust-desktop-no-gateway-preview.md)。以上合成和 Windows 生命周期结果均不代替真实 Codex 历史页或 CC Switch/Magpie owner 验收。
