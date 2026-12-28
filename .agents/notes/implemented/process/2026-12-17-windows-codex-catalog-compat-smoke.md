# Agent Note: Windows Codex 模型目录兼容 smoke

Status: implemented

## Problem

CC Switch 与 Magpie 的原生模型目录已有合成契约覆盖，但 Windows 预览尚无当前本机配置的真实 Rust 目录读取证据。真实会话验证必须使用已有运行时，只读查询，不得为测试创建、恢复或发送会话。

## Decision

Windows 目录兼容回归先运行 `bridge-codex` 的 CC Switch 活动 profile、Magpie 活动配置与非活动 provider 测试。只有 `LocalRuntime::connect_existing` 成功并通过当前 home/owner 核验后，才允许继续调用 `config/read` 和 `model/list`；若运行时预检失败即停止，不尝试另一条旧连接，也不连接其他会话。真实 Catalog API 还要求已登录的 Gateway profile，本次不初始化或修改预览账户。

## Verification

2026-12-17 在 Windows 上运行以下定向测试，各 1 项通过：

- `cargo test --locked -p bridge-codex cc_switch_native_catalog_uses_the_active_profile_without_external_api_fallback`
- `cargo test --locked -p bridge-codex active_profile_magpie_config_is_read_without_credentials_and_exposes_legacy_shape`
- `cargo test --locked -p bridge-codex inactive_magpie_definition_does_not_classify_the_current_provider_as_magpie`

首轮 Windows 运行发现测试将 Unix `/work/project` 当作绝对路径。`rust/codex/src/catalog.rs` 的测试 fixture 现按平台返回绝对路径，生产逻辑不变。本机只读目录探针读取索引后，`LocalRuntime::connect_existing` 返回不可用，因此未发送 `config/read` 或 `model/list`，也未执行恢复、发送、停止、审批或配置写入；探针退出后没有残留 `codex.exe app-server proxy --sock` 子进程。已删除临时探针源码。

本机进程检查发现 Magpie 进程及 3425 端口监听，未发现 CC Switch 候选配置目录。随后只向 `http://127.0.0.1:3425/v1/models` 发出一次无凭据 GET，禁用 HTTP 重定向且不打印响应正文；状态码为 200，JSON `data` 列表有 13 个字符串 ID。该结果只证明本机 Magpie 模型列表 endpoint 可读，不证明 Rust Gateway/app-server 目录链路兼容。Rust 运行时连接预检仍未通过，未运行已登录 Windows Tauri Gateway API 烟测；CC Switch 仍只有合成契约覆盖。

## Existing decisions reviewed

- [Rust 原生模型目录只读兼容 CC Switch 与 Magpie](../architecture/2026-12-17-rust-codex-native-model-catalog.md)：沿用活动 profile、provider 身份、Unicode 路由 ID 与只读 app-server 查询契约；本记录仅补充 Windows 测试证据和限制。
- [Rust Codex 被动运行时观察](../architecture/2026-12-16-rust-codex-passive-observation.md)：连接失败保持 fail-closed，不启动后台服务或恢复会话。
- [Windows Rust 预览替换记录](2026-12-16-windows-rust-preview-installation.md)：预览使用独立资料目录且尚未完成首次密码和登录，本次不改变该状态。

## Alternatives considered

绕开当前 app-server owner 预检直接发起目录 RPC，可以更快得到模型列表，但会跳过 Rust 运行时身份边界；因此停止在连接预检失败处。用 Magpie 监听端口自行构造 HTTP 模型请求不能证明 Codex app-server 与 Rust Gateway 的原生目录兼容，也可能借用绕过 Codex 的路由身份；本次不采用。

## Consequences

Windows 上 CC Switch、Magpie 的合成 profile 与分页协议有定向回归，且其路径夹具已可在 Windows 执行。当前真实 Magpie 服务存在，但 Rust 本机 app-server 连接未验证，真实目录与已安装 Tauri API 兼容仍未通过；CC Switch 当前未发现可用配置，不能进行实机验证。后续须先由受支持的 Codex App/CLI 建立可核验的新版 runtime，再登录 Rust Gateway，以现有会话做只读 API 验收；失败时仍不得绕过 owner 检查。
