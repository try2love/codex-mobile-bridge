# Agent Note: Rust Codex 已保存轮次的文件审阅

Status: implemented

## Problem

原版工作台可以在已完成轮次查看文件列表和当时保存的补丁。原 Rust 路径只提供工具活动中的路径和增删计数，`sync body` 的文件请求始终返回不可用。上游对新增、删除文件完整正文的修正因而没有对应的 Rust 审阅路径。读取当前工作区差异不能重建过去某一轮的修改，也会把历史权限扩大为任意文件读取。

## Decision

`bridge-codex` 从同一份有界 rollout 和签名活动游标读取指定文件补丁。公开历史仍只包含路径和计数，不包含原生 payload、工具参数、补丁正文或路径选择权。新增、删除的原生全文按明确类型转换为 unified patch，正文内的正负号和 `@@` 仍是普通文件内容。更新保留原记录中的补丁。保存的 `item_completed` 文件事件按所属线程及回合核验，与直接保存的文件活动共用投影。状态失败、被拒绝或尚在执行的工具不产生文件证据。

Linux CLI 的现有 `sync` 投影在明确完成的轮次中聚合已读取的文件活动，复用原版 `fileChanges`、`fileSummary` 和 `body fileIndex` 契约。摘要版本绑定全部已读取的来源、文件顺序和补丁版本。同一路径的多次操作按记录顺序累计，标记为 recorded，不冒充最终净差异。请求必须携带当前摘要版本和文件序号；服务器选择原活动及原文件，逐段读取最多 16,000 个 Unicode 码点。活动回合不展示摘要，也不能借旧摘要读补丁。补丁读取不打开工作区文件，不启动或恢复 Codex，不取得写权限。

本机、受管 SSH 和 WSL 共用应用层只读契约。独立助手只接受协议修订 16，旧助手必须显式升级，不能降级到 Python 或旧消息格式。每个文件最多选择 128 个有序原活动，类型化请求总量限于 56 KiB；完整累计补丁限于 8 MiB。未知原生字段不外传。Tauri 保持本机命令宿主；已有桌面页面继续使用原版界面，不增加迁移专属控件。

## 关联决策审计

- [Rust 工具活动安全投影](2026-12-19-rust-codex-tool-activity-history.md)部分重叠：路径、计数、白名单、有界读取和未知字段不外传仍成立；本决定仅扩展显式选择后的已保存文件补丁读取。
- [Tauri 历史活动摘要](../../implemented/feature/2026-12-20-rust-tauri-codex-history-activity.md)部分重叠：现有桌面摘要和原版界面保持不变，不把原始 payload 交给页面。
- [当轮审阅](2026-12-08-codex-responsive-turn-review.md)定义原版展示及分片契约；Rust 数据来源实现同一契约。
- [受管助手](../../implemented/architecture/2026-12-21-tauri-managed-ssh-helper.md)和 [CLI 只读 SSH](../../implemented/architecture/2026-12-23-rust-linux-cli-ssh-readonly-helper.md)继续约束安装确认、目标身份及只读权限。
- [当前 AI 协议](../../implemented/simplification/2026-12-28-current-ai-protocols.md)继续约束原生接入，历史存档格式和 Bridge 助手各有独立的数据契约。没有完全吸收或需要归档的旧决定。

## Alternatives considered

直接公开原生活动 payload 可少维护一层投影，但同时暴露参数、元数据和无关文件正文，不能沿用既有历史权限。改读当前 Git diff 可直接复用现成适配器，却无法证明结果属于所选轮次，也不能恢复已删除文件。保留统计而让文件请求永久不可用可以维持当前边界，但不满足原版工作台运行链迁移，因此采用按游标和版本选择的有界补丁读取。

## Testing

- Windows `cargo test --locked -p bridge-codex history:: --lib` 通过 21 项，覆盖 20,000 行完整存档、原生完成事件、Unicode 续页、空文件、过期游标、错误版本、来源顺序及外部线程和回合。
- `api::tests::history_sync::recorded_files` 的 3 项 HTTP 测试核对原版摘要、分片、同统计内容变化、登录缺失、其他会话、文件序号及活动回合的旧摘要失效。测试不恢复线程，不读取当前工作区文件。
- 独立 `bridge-remote` stdio 测试在空 PATH 下用后续进程读取同一签名文件选择及 Unicode 续页；协议测试拒绝旧修订。
- `turn-review.spec.cjs` 和 `history-transfer-ui.spec.cjs` 在 Chromium 与 WebKit 宽窄屏合计通过 92 项。另行重复运行文件审阅场景 16 次均通过。预取已经带回行时，后续 `known` 请求可以省略重复 `rows`，两次版本核验都从 `index` 读取摘要。显式展开并选择文件后才请求补丁。Linux x64 的 CLI 包另验文件审阅、Unicode 续页、终端分离和确认停服，随包助手使用修订 16。

## Consequences

原版工作台可以按需查看已保存文件证据，补丁传输与普通历史读取分开。代价是只有落在当前有界历史窗口且原生记录仍可核验的补丁可读取；缺失证据明确不可用，不能从工作区或另一个线程填补。累计补丁不能重建最终文件，不能宣称有完整上下文；只有单次新增或删除的完整正文可以声明文件完整。助手协议变化需要重新构建随包资源并显式升级已部署助手，编译通过不能代替异机验收。
