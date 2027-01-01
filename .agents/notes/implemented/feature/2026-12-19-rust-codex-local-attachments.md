# Agent Note: Windows 本机 Rust Codex 文件附件

Status: implemented

## Problem

Rust Gateway 的 Windows 本机 Codex CLI/IDE 发送链已能提交文本、Skill 与项目引用，但共享聊天界面还允许用户选择上传文件。若 Gateway 只接受文本，或把上传记录中的绝对路径直接当作可信输入，附件要么无法使用，要么会扩大跨会话读取边界。

## Decision

仅为 Windows x64 上已经显式恢复、owner 已核验且当前空闲的本机 Codex CLI/IDE 会话开放附件上传。SSH、WSL、Codex App、Linux、macOS 与未明确声明 `attachments` capability 的会话不获得此能力。

Gateway 将上传保存到 Rust profile 的私有目录，并以 thread UUID 和 upload UUID 派生存储路径；同一附件标识的重试仅在文件名与 SHA-256 一致时幂等。单文件最多 20 MiB，每条消息最多 10 个附件、总计 100 MiB。上传与缩略图路径要求保留在私有存储根目录内，文件名、格式、尺寸及线程归属均由服务端校验。

发送仅接受当前 thread 的上传 UUID。Gateway 从受限台账推导原文件路径，重新打开文件句柄并核对大小与 SHA-256；不使用客户端绝对路径或未经核验的元数据路径。提交前继续核验同一 live owner 与 idle 状态，并复用既有持久化发送回执；未知结果不重放。图片使用公开 app-server 输入 `localImage`，不把图片路径拼入提示词；其他文件以用户可见名称和服务端验证过的本机路径加入既有文件提示包装。

图片历史展示使用 thread-scoped 私有预览标识，响应不泄漏 profile 原始路径。附件预览、缩略图与上传仍受本机管理上下文、登录/CSRF、请求体上限和会话 capability 门禁约束。

## 当场审计

- [显式恢复、纯文本发送与精确停止](../architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)继续定义 owner、live session、idle gate 与未知回执边界；本篇只扩展其普通文件发送能力。
- [Rust Codex 项目引用](2026-12-18-rust-codex-project-file-references.md)仍使用不复制项目内容的文本路径引用；上传附件是独立的用户选择与文件存储能力，不改变项目引用语义。
- [原生启动链旁路接入提案](../../proposed/architecture/2026-11-29-codex-unmodified-native-attachment.md)讨论的是附着原生运行时而不是文件上传，故不与本决定合并，也不改变其 proposed 状态。
- 既有 Python/Claude/DSH 附件笔记属于其他运行时与协议；本篇不宣称其能力或历史数据格式可迁移至 Rust Codex。

## Alternatives considered

保持所有 Rust 附件入口关闭可以避免平台间不对称，但会使已经实现且经过 Windows owner 核验的本机文件通路无法使用；因此只在当前通过核验的平台与来源启用，而不推断跨平台支持。把图片路径写入普通提示词实现最简单，但会失去公开原生 `localImage` 输入语义；因此图片使用原生输入，路径不进提示词。直接信任上传 JSON 中的路径可减少读取和哈希成本，但会允许伪造或跨线程路径；因此每次发送都从线程与附件身份重建路径并验证打开句柄内容。

## Consequences

- 收益：文件能力受 `attachments` capability、Windows x64、本机来源、显式恢复、owner、空闲状态、thread scope 与摘要复核共同限制；客户端不能指定任意本机路径。
- 代价与已知上限：上传副本占用 Gateway profile 的私有存储空间，单消息总量限制为 100 MiB；非图片通过路径提示传递，不等同于 app-server 的原生多模态文件字段。其他平台和来源保持关闭，只有对应原生 owner proof 与完整回归到位后才可扩展。
- 验收边界：合成测试和编译不能证明真实 Codex 会话接受文件。当前 Windows 安装包与真实 CLI/IDE owner 上的上传、预览、发送及历史回看仍需单独 smoke，不操作真实会话时不标记通过。

## Verification

Linux ext4 workspace 上 `cargo test --locked -p bridge-gateway -p bridge-codex -p bridge-platform` 通过：Codex 86 项通过、1 项忽略；Gateway 83 项及 lifecycle 2 项通过；Platform 11 项通过。相同 crate 的 Clippy `--all-targets -- -D warnings` 与 `cargo fmt --all -- --check` 通过。定向用例覆盖附件 ID 前置校验、私有上传存储与重试、thread-scoped path、摘要/图片类型复核、原生 `localImage` 输入、图片历史路径脱敏、上传认证/CSRF/body limit，以及 symlink 拒绝。Windows native `bridge-platform::verified_file::reports_the_path_of_the_open_handle` 通过 1 项，`bridge-gateway uploads::tests` 通过 4 项；Node `tests/attachments-activity.test.cjs` 通过 16 项，`npm run verify-notes` 检查 500 篇笔记通过，11 crate 边界检查通过。最新 Windows 包经事务 `.local/windows-preview/20261219-022420-936/record.json` 安装，7/7 payload 摘要匹配并启动；匿名 Gateway 健康为 HTTP 200，但未登录且没有真实 Codex owner 附件 smoke。安装细节见[Windows Rust 附件预览更新](../process/2026-12-19-windows-rust-local-attachments-preview.md)。
