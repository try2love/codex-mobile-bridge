# Agent Note: 原版桌面更新页的 Rust 发布验签与下载缓存

Status: implemented

## Problem

原版桌面更新页每次打开都请求历史版本和缓存，Tauri 只有静态快照，两个请求都失败。现有 Electron 清单签署另一种安装布局，Rust 构建候选只有本机摘要。若把其中任一当作 Rust 可安装版本，下载者无法确认目标运行时和资料兼容性。

## Decision

沿用原版桌面更新页、固定官方发布源与仓库发布公钥。用独立的 `bridge-rust-update.json` 签署 Rust 归档下载信息，签名只授权校验下载。查询、历史选择、缓存和按渠道跳过由 Tauri 本机处理。Windows 已登记的 Rust 安装另验安装授权，ZIP 预览使用原预览事务。Linux CLI 服务独立于桌面应用更新。

原版页面只提交渠道或一次选择的 UUID。主窗口通过 Tauri 读取固定仓库，历史记录逐页加载，单页上限 8 MiB、共 64 MiB，禁止目录重定向。只有明确选择或手动检查才读取至多 256 KiB 的签名信封。先用内置 Ed25519 公钥验证原始字节，再核对产品标识、运行时、下载用途、版本、平台、架构、文件名、大小和摘要。渠道检查只考虑更高版本，显式历史选择允许同版和旧版。刷新历史使旧选择失效，空渠道沿用原版提示。原版预览模式只做手动检查。

在发布环境调用 `scripts/sign-rust-update.cjs` 生成下载签名。该命令重新读取各自的归档和 sidecar，核对发布公钥，拒绝覆盖同名签名。桌面只向原站和允许的 GitHub 资产 CDN 请求归档。流式写入私有临时文件，按 1 GiB 上限、签名长度和 SHA-256 校验后才发布，拒绝覆盖既有文件。复用时重新读完整包验摘要。删除只接受规范缓存名，确认主按钮使用当前语言的删除动作，关闭窗口和取消都终止请求。明确确认后重验目录及整批文件身份，逐项删除前再次核验。下载、删除和版本选择互斥，桌面退出取消尚在等待的操作。

Windows x64 安装交接还要求 `bridge-rust-windows-install.json`。它绑定 `windows-install` 用途、`nsis-user-swap-v1`、`rust-gateway-v1`、同版 ZIP 和 Setup 的完整资产信息。主窗口核验当前程序、版本、用户登记和文件，在原生对话框确认后下载。创建进程前持有已验安装器的只读句柄并复核身份，参数固定为 `--bridge-upgrade`。交接后使本次选择失效，用户保存工作并退出应用后再在 Setup 确认。窗口退出时取消仍在等待的请求，避免延迟启动安装器。

## 当场审计

- [完整快照](../../implemented/bug-fix/2026-12-17-tauri-unsupported-update-snapshot.md)的版本字段仍适用，静态禁用的查询、下载由本篇接替。[候选元数据](../../implemented/process/2026-12-23-rust-candidate-update-metadata.md)继续只描述离线构建，签名命令独立。
- [渠道](../../implemented/feature/2026-11-20-explicit-update-channels.md)和[历史与缓存](../../implemented/feature/2026-11-21-release-history-and-download-cache.md)的选择、确认与复核约束适用。旧安装器交接、[移动更新](../../implemented/architecture/2026-12-24-rust-mobile-update-runtime.md)和 [Gateway](../../implemented/architecture/2026-12-20-rust-desktop-command-host.md)各自独立。
- [产品身份和资料迁移](../../proposed/architecture/2026-12-22-rust-tauri-product-identity-profile-transition.md)与[整体迁移](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)继续跟踪正式升级、回滚与各平台验收。未发现同目标的废弃提案。

## Alternatives considered

- 直接复用 Electron 签名清单可省去独立发布格式，但对应 ZIP 是另一种产品运行链。旧版身份和数据格式证明无法授权替换 Tauri。
- 从 GitHub 摘要或候选 sidecar 下载可减少一次请求，但缺少现有发布者签名绑定。离线包仍用于隔离安装验证。

## Consequences

手动检查渠道与历史选择都返回 `canDownload` 和本次签名核验产生的候选 ID。仅有下载授权时复用原版“下载所选版本”按钮，点击只提交 `downloadUpdate`。安装授权和本机登记均通过时才提供 `canInstall`。选择变化或本次跳过后旧 ID 失效，再次手动检查可以显式下载已跳过的版本。两个入口共用缓存、进度与互斥控制。交接成功只表示已打开安装器，实际交换由 Setup 验证。

用户可在现有页面选择版本、下载和清理本机缓存。发布者须额外签署 Rust 资产，已校验的文件占用独立桌面资料目录空间，须显式删除。正式安装、升级及跨版本恢复仍须单独验收。

## Verification

Windows x64 和 WSL Debian x64 的 `bridge-desktop updates::` 覆盖验签、平台与渠道、分页、过期 ID、并发互斥、错误重定向、响应长度、缓存复用和删除前目录及文件被替换。Windows 额外运行 `live_release_index_uses_the_pinned_repository_without_creating_cache -- --ignored` 访问官方 API，未匹配 Rust 签名版本。Node 签名测试用独立临时发布者，Rust 测试使用合成响应。正式发布密钥、线上归档下载和原生删除对话框仍待真实验收。
