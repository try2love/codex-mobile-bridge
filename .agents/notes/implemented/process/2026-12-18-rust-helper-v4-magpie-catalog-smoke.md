# Agent Note: Rust SSH helper v4 Magpie 目录只读烟测

Status: implemented

## Problem

Rust stdio helper 已升级到版本 4，加入模型目录与会话发现诊断 typed 请求并拒绝旧协议帧，但之前只在 fixture 中验证。需要确认当前 Windows 包内 Linux x64 helper 可在授权 SSH 主机上读取真实 Magpie 模型目录，同时不恢复、发送或修改真实会话。

## Decision

使用已核验 `known_hosts` 的 OpenSSH 连接 `10.17.24.100`（`StrictHostKeyChecking=yes`），将 Windows Rust 预览包内 helper SHA-256 `ec62749fec87a510d3ce36cc3b0b52654230b19abf793916f87e178f806a41ba` 临时传到目标用户 `root` 的精确版本+摘要缓存路径。上传前验证本地文件摘要，上传后在远端重新计算并匹配；本次只运行 v4 `Hello`、只读 `List` 和只读 `ModelCatalog` typed 请求。List 的响应只在本机内存中用于选出 `model_provider=magpie` 的既有 thread，不记录或打印 thread ID、标题、cwd、模型 ID 或会话正文；目录读取通过既有 app-server socket 请求 `config/read` 和分页 `model/list`，不请求恢复、审批、停止、发送或任何写方法。

helper 启动会在同一个版本+摘要缓存目录创建私有 `history/cursor.key`。烟测结束后仅删除本次新建缓存内的 helper、manifest、cursor key 和可安全移除的空子目录；随后确认该精确版本+摘要目录不存在，Codex socket 与 Magpie provider 配置仍在。没有启动常驻服务，也没有改写 Codex 配置、历史或 app-server 状态。

## Existing decisions reviewed

- [Rust SSH 只读 Gateway 路由](../architecture/2026-12-17-rust-ssh-readonly-gateway.md)：v4 helper、HostId Gateway 与 provider 读取继续保持只读边界；本 smoke 只验证 helper 直连，不把结果当作 Gateway HTTP 验收。
- [Rust Codex 原生模型目录](../architecture/2026-12-17-rust-codex-native-model-catalog.md)：读取当前 provider 的配置与模型列表，不读取认证文件、不写配置、不启动或恢复 thread。
- [Direct Codex 退役旧连接](../simplification/2026-12-17-codex-direct-connection-retire-legacy-fallback.md)：只连接已存在的新版控制 socket，旧 proxy 协议不作为回退。
- [Windows Rust 预览替换](2026-12-16-windows-rust-preview-installation.md)：安装事务、包摘要和真实 Gateway/UI 验收保持分开记录。

## Alternatives considered

仅运行合成测试无法证明目标主机上的 app-server、活动 Magpie provider 与当前 v4 binary 互通，因此进行了真实只读 helper 烟测。通过 Windows 预览的登录后 Gateway/HostId API 进行完整链路验收仍未完成；当前预览尚未启动 Gateway/登录，且没有经过该预览链路的 app-server owner 核验，因此不把 helper 直连结果扩大为桌面端端到端结论。调用 `thread/resume` 或其他写 RPC 会改变真实会话状态，明确不采用。

## Consequences

v4 helper 握手报告 Linux x86_64，目标索引返回 100 条 session metadata，找到一个既有 Magpie thread；模型目录返回 `modelSource=magpie`、22 个 model，当前 model ID 存在于目录。测试没有暴露或保存 thread ID、标题、cwd 或模型 ID。目标主机保持既有 app-server socket 和 Magpie provider；临时 helper 与 cursor cache 已清理并验证目标版本+摘要目录缺失。

这是实际目标上的 v4 helper 与 Magpie 只读模型目录证据，不证明 Windows Gateway HostId 路由、Tauri 登录/UI、SSE、远端写操作或首次部署产品流程。CC Switch 未发现可用活动 profile，仍只有 `bridge-codex` fixture 合成契约回归通过；当前 Windows 预览与 Python 客户端的整体退役验收也未完成。

## Testing

- Windows 包 helper SHA 与远端 SHA-256 均为 `ec62749fec87a510d3ce36cc3b0b52654230b19abf793916f87e178f806a41ba`；SSH 使用 StrictHostKeyChecking，测试结果为 v4、Linux x86_64、100 条索引行、Magpie 目录 22 个模型且当前模型匹配。
- `cargo test --locked -p bridge-codex`：83 项通过、1 项忽略。该测试包含 CC Switch 活跃 profile/Unicode 路由 ID 与 Magpie 活跃配置/endpoint 优先级等 fixture 回归，不代替 CC Switch 实机验收。
- 远端未进行 Python、常驻服务、Codex 配置写入、历史读取、会话恢复、发送或审批操作；版本+摘要缓存清理后再次核验为不存在。
