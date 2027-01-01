# Agent Note: Rust 本机工作区 Git 状态与差异读取

Status: implemented

## Problem

现有 Web 工作台仅在由 Linux `bridge-cli` Gateway 提供服务时通过兼容 HTTP 路由读取会话项目的 Git 状态与文件差异；Tauri 桌面不承载该 HTTP 服务。Rust Gateway 迁移若让页面自行提交工作目录，或直接运行浏览器提供的 Git 参数，会使会话身份与路径脱离，并扩大文件读取边界。

## Decision

Rust Gateway 通过已认证的 `GET /api/sessions/{id}/git-status` 和 `GET /api/sessions/{id}/git-diff` 提供只读本机接口。每个请求先按 session ID 解析本机 Codex 工作区；缺少会话、cwd 不存在、非本机目标或路径校验失败时关闭请求，不接受客户端指定工作区根目录。

Git 适配器以参数数组调用本机 `git`，禁用 pager、可选锁和终端提示，并将仓库范围固定在已核验 cwd。相对路径拒绝绝对路径、反斜杠、控制字符、`.`、`..`、`.git` 和盘符语法；差异读取仅允许仓库状态中的普通文件并拒绝符号链接。状态与差异响应有输出、行数和分页上限；冲突、未跟踪、二进制及超大内容使用明确类型，不执行暂存、提交、切换分支或其他写命令。

当前原版 Git 面板的 `view`、`includeBranches`、`versioned`、`firstDiff` 是只读提示，HTTP 查询显式接收并继续返回完整核验结果，未知字段仍拒绝。没有版本缓存时不声明未变化，也不由这些提示扩大项目或主机权限。已暂存差异只读 HEAD 与索引，即使工作树文件已删除也可预览；读取未暂存的非删除文件仍校验普通文件边界。

执行只读 Git 前有界读取有效配置中的过滤器名称，在该子进程以最高优先级清空 `filter.*.clean`、`filter.*.process` 并关闭 `filter.*.required`。所有差异入口显式传 `--no-textconv` 和 `--no-ext-diff`，避免查看状态或差异触发仓库配置的外部程序；全局配置不被改写，配置读取失败或超限时拒绝操作。

## Alternatives considered

从请求中接收任意本机路径会让登录用户探测会话之外的文件，拒绝。把 Git 作为 shell 字符串运行会引入参数注入风险，拒绝。暂不迁移 Git 写操作；只读状态与差异已满足工作台浏览需求，写入还需独立的确认、身份和结果未知契约。

## Testing

- Gateway 合成测试覆盖认证拒绝、session cwd 绑定、状态/差异读取、路径遍历拒绝、未知会话和无效 cwd。
- Git adapter 单测在临时仓库覆盖 tracked 与 untracked 文件的只读状态和差异，以及越界路径拒绝。
- 原版完整 URL 覆盖四类兼容提示、历史与详情、分支列表，并保留未知参数和过期版本拒绝；临时仓库覆盖暂存后删除工作树文件，以及 clean/process/textconv 配置的哨兵程序不会运行。
- `bash scripts/cargo-linux.sh test --offline --locked -p bridge-gateway`：103 个单元测试与 2 个生命周期测试通过。
- `cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs` 与 `npm run verify-notes` 通过。

## Consequences

现有工作台可从 Rust Gateway 读取本机 session 对应的 Git 变更与文件差异，但没有获得任何 Git 写能力。SSH/WSL 的 Git 路由、Git 历史及写入功能不由这次本机只读切片声明完成；Python 客户端运行链也尚未整体退役。

## Related decisions

- [本机工作区文本预览](2026-12-18-rust-local-workspace-text-preview.md)
- [当前 Tauri 桌面命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)
- [完整 Rust + Tauri 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)
