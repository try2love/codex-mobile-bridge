# Agent Note: Rust 本机工作区 Git 历史读取

Status: implemented

## Problem

Rust 工作台已有本机 Git 状态与当前差异读取，但提交历史、提交文件列表、历史差异和本地分支仍依赖 Python `GitWorkspace`。直接把提交标识或路径拼进 Git 参数会扩大读取范围，截断提交文件列表则可能让历史差异显示不完整。

## Decision

Git 适配器按调用方传入的已验证工作区 cwd 建立仓库上下文，并保留 cwd 相对仓库根目录的 scope。历史按 `all` 或 `current` 查询，限制为 1–1000 条；提交详情只读取仓库相对 cwd 的变更。历史差异先以完整 40/64 位小写对象 ID解析提交，再从 raw diff-tree 的对象 ID读取内容，不接受分支名、缩写 ID 或路径拼接式 revision。分支列表只枚举 `refs/heads/`，不展示远端分支。

Git 命令始终使用参数数组；运行前移除继承的 `GIT_*` 环境变量，并禁用可选锁、pager、lazy fetch、外部协议和 fsmonitor。每条读取限时 10 秒，stdout 与 stderr 分开设上限；过大输出返回安全错误，不向调用方透出 Git 错误文本。相对文件路径拒绝绝对路径、反斜杠、盘符、控制字符、`.`、`..` 和 `.git`。

历史差异覆盖根提交和重命名，子模块返回 `submodule` 类型；blob 超过 512 KiB 或文本总行数超过 8,000 行返回 `large`，含 NUL 或非 UTF-8 内容返回 `binary`。普通文本只写入系统临时目录，再调用 Git `diff --no-index` 生成有界 unified diff；临时文件不进入仓库，返回头部改写为 cwd 相对路径。

## Alternatives considered

按请求提供任意本机路径或把路径拼入 `revision:path` 可以减少 Git 调用，但会绕开会话 cwd 与路径边界，因此不采用。自行实现行级差异会复制成熟工具的比较逻辑并增加无界复杂度；使用 Git 的 `--no-index` 比较受限临时文件更简单，也不改变用户仓库。

## Testing

临时 Git 仓库单测覆盖根提交、子目录 scope、历史分页、重命名及其 oldPath、越界与 `.git` 路径拒绝、无效短 revision、本地/远端分支隔离、二进制内容和超大 blob。Windows 原生 `cargo test --offline -p bridge-gateway git::tests` 串行与并行均通过 4 个 Git 夹具；Linux WSL `bash scripts/cargo-linux.sh test --offline -p bridge-gateway git::tests` 通过 4 个 Git 夹具。完整 Gateway 测试通过 106 个单元测试与 2 个生命周期测试。

## Consequences

Rust Git 适配器可在不启用暂存、提交、切换分支等写操作的情况下提供历史浏览能力。session ID 到 cwd 的认证解析仍由 API 层负责；SSH/WSL Git 历史及 Python 客户端运行链退役不由本切片声明完成。历史差异通过临时文件运行 Git，带来一次受限临时磁盘写入，但避免写入真实工作区。

## Related decisions

- [Rust 本机工作区 Git 状态与差异读取](2026-12-20-rust-local-git-status-and-diff.md)
- [Git 历史按需读取](../bug-fix/2026-11-20-git-history-on-demand.md)
