# Agent Note: Windows Overview 旧 WSL Codex 目标迁移卡片

Status: implemented

## Problem

Rust 私有 WSL 目标登记已经支持显式导入旧 Python `codex-entries`，但 Windows Tauri Overview 没有可见入口。用户无法知道旧目标是否待迁移，也容易误以为启动时会自动合并旧登记。

## Decision

Windows 且 `desktopServiceMode=cli-only` 时，Overview 显示只读“旧 WSL Codex 目标”卡片。卡片只调用 `wslLegacyTargetPreview(null)`，展示旧登记中的 distribution、user、label 以及每行的已导入/待导入状态和总 pending 数。存在待迁移目标时，“导入到 Rust”按钮直接调用 `wslImportLegacyTargets(null)`；页面不重复确认，Tauri handler 负责原生确认对话框。取消、完成和无变化结果均直接显示后端返回的只读快照。

卡片在 Linux、非 cli-only 桌面或缺少这两个 Rust action 时隐藏；前端不提交 distribution/user/home，不调用 WSL shell，不启动发行版，不读取账号，也不改变旧 Python 行为。

## Verification

- 两份 Rust adapter 同步暴露 `wslLegacyTargetPreview` 与 `wslImportLegacyTargets`，action 参数保持 `null` 转发。
- Overview 资源和 Tauri frontend 镜像保持一致；非 Windows/managed 模式不会读取或显示卡片。
- `node --test tests/rust-wsl-running-ui.test.cjs tests/rust-tauri-wsl-legacy-target-ui.test.cjs`：6 项通过。
- `git diff --check`：通过。
- 后端导入确认、旧文件只读与不唤醒 WSL 的边界沿用[显式导入旧 WSL 目标](../architecture/2026-12-21-rust-wsl-legacy-target-import.md)。

## Alternatives considered

- **启动时自动导入** — 会绕过用户确认并隐藏旧/新资料边界，因此不采用。
- **页面自行弹出确认框** — 会与 Tauri 原生确认重复，且不能绑定后端重新读取和写入门禁，因此页面只转发 action。
- **让页面填写 WSL 目标字段** — 无法证明旧登记身份，增加任意路径风险，因此只展示后端已核验的旧目标。

## Consequences

用户可以先在 Windows Overview 观察旧 WSL 目标，再明确同意一次性导入 Rust 私有登记。该卡片不代表 WSL 账号切换、会话读写或 Claude WSL 已迁移。
