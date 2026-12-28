# Agent Note: Tauri 本机 Codex 只读账户页

Status: implemented

## Problem

Tauri 已使用 Rust app-server 命令读取活动 Codex 身份，但账户页仍整个隐藏，Rust
命令返回的列表还是空数组。若复用旧 Electron 页面默认逻辑，打开页面会加载客户端
清单、WSL、额度和 Python account management；这些都不是 Rust 桌面能力。

## Decision

Tauri `accounts({entry:"desktop",action:"list",resetForecast:false})` 只连接选定
`CODEX_HOME` 下已存在的 Codex app-server，并返回一个确定性 SHA-256 ID 的只读活动行，
以及 `current`、`activeId`、`canSwitch:false`、`canManageDesktop:false`。行字段限于
id/name/kind/readOnly/profile/provider/model 和官方 ChatGPT 的 email/planType；不返回
token、API key、base URL、账户 owner、额度或 refresh 状态。ID 算法与 Rust Gateway
只读账号行一致；signed-out 身份不伪造账户行。

账户页成为 Rust/Tauri 可见页面，并继续使用 `AccountsPanel` 的只读快照模式：构造时先
隐藏管理/导入/重命名/客户端运行时控件，读取完成后仍维持只读状态。活动身份只允许原页面的模型目录查看；只有官方 ChatGPT 活动身份还允许只读加载与身份绑定的额度窗口。详情读取仅按摘要身份 ID 命中活动行，不授权档案账号详情或任何写入。该模式不加载
旧客户端 inventory、Claude/DeepSeek/ZCode/Antigravity、WSL、quota continuation 或
账户写入。Electron 继续用原有完整面板；该改动不改变 legacy UI 能力。

## Alternatives considered

整页继续隐藏不利于用户核验当前实际 Codex 身份；复用原页面全部能力会把 Tauri UI 的
本机读取扩张为未迁移的凭据、切换和额度操作。新增只读页面组件会重复既有展示逻辑，
因此由共享面板显式提供 Tauri-only read-only snapshot mode，并让 Tauri 命令对写请求
仍失败关闭。

## Consequences

Windows Tauri 用户现在可以查看当前活动 Codex profile/provider/model 和允许展示的
官方身份字段，并可在活动身份核验范围内读取模型目录与官方 ChatGPT 额度。模型目录
通过原生 app-server 的活动配置和用户既有 CC Switch/Magpie/API profile 读取；没有活动
会话索引时也不把最近项目配置借给账号页。CLI/SSH/WSL、账户保存/切换/删除、登录、
额度写入和其他 Agent 仍未迁移；这些旧消费者不能因此删除。

## Verification

- `cargo test --offline -p bridge-storage -p bridge-desktop`：45 项通过，含安全账户行、
  signed-out 处理、Profile 迁移和桌面无 Gateway 回归。
- `node --test tests/desktop.test.cjs tests/accounts-ui.test.cjs tests/rust-account-identity-ui.test.cjs`：204 项通过。
- 回归证明 cli-only 账户页只读取一次 `entry=desktop` 只读列表，不调用客户端 inventory；
  只读面板在首个响应之前隐藏写控件并拒绝 mutation。
- 真实 Codex app-server account model/official quota 和实际 Windows 账户页截图仍待现场验收。
