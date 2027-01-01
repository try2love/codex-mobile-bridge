# Agent Note: Rust Gateway 本机项目文本预览

Status: implemented

## Problem

Rust Gateway 已提供本机 Codex 项目的目录列表、文件元信息和发送前路径核验，但共享工作台的普通文本文件预览仍请求旧 `/workspace/preview`，Rust 路由未实现。新 Rust 客户端因此不能使用现有只读文本预览，直接回退 Python 又违反客户端运行时迁移边界。

## Decision

Rust Gateway 提供受本机管理权限及已核验 Codex 项目 `cwd` 限定的 `/api/sessions/{id}/workspace/preview`。处理请求时复用项目相对路径解析与项目根对象身份复核，只打开普通文件；符号链接/reparse 会被拒绝。文件打开后还通过 OS 文件句柄解析最终路径，并与已核验的规范路径比较，避免检查后目录被替换为项目外链接导致读取越界。读取最多消费 512 KiB + 1 字节；文件在元数据阶段已超过 512 KiB 时不读取正文。有效 UTF-8 文本移除 BOM 后返回既有 `name/path/size/modified/kind/text` 结构；二进制、含 NUL、非法 UTF-8 或超限文件返回 `kind: binary`，不返回正文。Rust 响应标记 `downloadable:false`，工作台因此不展示尚未迁移的下载按钮。此端点不调用 Python，不提供宿主范围、远端、图片、PDF、下载、上传或 Git 访问。

## 当前 Gateway 下载与预览

Unix 项目目录列表从已核验根目录以 `openat`/`O_NOFOLLOW` 逐层取得目录描述符；枚举与子项 `fstatat(AT_SYMLINK_NOFOLLOW)` 使用同一保留句柄。请求期间路径被改名或替换成项目外符号链接时，不重新按字符串路径读取目标。符号链接和特殊文件只显示为 blocked，不打开设备或跟随目标。目录列表完成后继续复核项目根身份。

Linux CLI 在同一项目边界内支持 PNG、JPEG、GIF、WebP 预览及本机普通文件的有界下载。下载从单独的临时快照提供 ETag、Range 和 If-Range，响应结束或断开才释放槽位。普通点击与预览下载核对[当前文件传输阈值](2026-11-30-bounded-directory-upload-policy.md)。Tauri 的本机文件命令范围见[桌面工作区](2026-12-20-rust-tauri-local-workspace-commands.md)。

## Alternatives considered

继续让页面显示预览不可用直到工作区全量迁移，避免暂时支持一个子集，但会让新 Rust 客户端连普通只读源码都无法查看；本次只补现有文本契约，其他格式仍显式不支持。让 Rust 通过旧 Python Gateway 获取文件也可复用完整行为，但会保留跨运行时调用并违背迁移目标，因此拒绝。

## Consequences

新 Rust 桌面和 Linux CLI 工作台能使用同一套本机项目文本预览，而不依赖 Python 代理；认证、本机管理权限、线程来源、路径范围和文件上限均保持受限。二进制与超限文件仍可被列出及查看大小，但当前 Rust 客户端不会提供其下载，也不支持图片/PDF。本次只验证合成文件系统和 Windows x64 编译，不构成已安装 Rust 包、真实 Codex 会话或其他平台的文件系统验收。

## Testing

`cargo test --locked --offline -p bridge-gateway` 78 项通过，覆盖 UTF-8/BOM、NUL、非法 UTF-8、512 KiB 边界、路径/符号链接拒绝及已认证 API 的本机项目 scope；Windows x64 `cargo check`、Gateway Clippy、11 crate 架构边界、Rust 格式与 6 项 `node --test tests/workbench-host-files.test.cjs` 通过。最终句柄路径校验加入后需重新运行相关 Rust 平台/Gateway 测试、Windows 检查和笔记门禁。

## 历史决策审计

检索到[只读源码预览](2026-10-13-source-code-view.md)和[PDF 阅读与隔离 HTML 预览](2026-10-13-pdf-html-preview-and-source-mode.md)：它们定义既有渲染及 PDF/HTML 隔离行为，与 Gateway 文件读取边界部分相邻，本篇不改动其渲染契约，也不声称迁移了 PDF/HTML 或下载。未发现覆盖 Rust Gateway 本机 workspace HTTP 预览的活跃提案。
