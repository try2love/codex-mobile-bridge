# Agent Note: Rust 工具包与 Python 残留审计

Status: implemented

## Problem

Rust 迁移需要一个可独立构建的审计入口，持续列出仍受版本控制或新建且未忽略的 Python 文件，以及工作流、脚本和源码中的活动 Python 调用点。没有该入口，移除 Python 运行时后仍可能遗留无法发现的启动路径。

## Decision

workspace 收录独立的 `bridge-tools` 包，唯一职责是提供维护工具；业务 crate 永远不得依赖它。工具二进制放在 `rust/tools/src/bin/python-residual.rs`，以 Git 的 tracked 与 non-ignored untracked 文件清单为扫描边界。审计排除历史决策笔记，并扫描活动源码、工作流与脚本中的解释器调用。普通模式输出残留清单；`--strict` 在任何 Python 文件或活动调用点存在时以非零码退出。

工作树是本次审计的对象。Git 索引仍列出待删除的脚本，枚举后按实际存在的文件计数。读取或文件元数据错误需明确报告。解释器命令按完整单词和调用位置识别，避免把 `clippy --locked` 的结尾和中文错误文案计入。Windows 与 Unix 统一按路径组件排除历史记录。静态检查同时识别桌面 worker 的解释器选择、远端内联脚本、工作流和直接进程调用。

边界脚本把 `bridge-tools` 的本地依赖限定为共享插件打包库，并显式限制外部依赖。依赖图检查拒绝任何业务 crate 指向工具。工具只使用本地 Git 清单和文件内容，不启动 Python、不连接服务，也不修改被扫描文件。

## Alternatives considered

### 将扫描器留在 Node 脚本中

Node 已用于仓库检查脚本，复用它会减少一次 Rust 编译。不过，Rust 迁移的审计入口会继续依赖非 Rust 实现，且不能验证新增工具 crate 的隔离边界，因此采用 Rust 二进制。

### 将工具放进业务 crate

这会使维护命令与运行时依赖共用包边界，并增加产品 crate 的职责。独立叶节点保留了可运行审计工具，同时避免工具依赖倒灌到运行时。

## Consequences

工具额外占用一次 Cargo 构建，但能以仓库统一工具链提供可重复的严格门禁。Git 文件枚举自动包含已跟踪和未忽略的新文件，忽略目录不会污染清单；历史笔记不会被误报为活动调用。调用识别是静态文本规则，新增解释器写法需要同步扩展识别规则，避免漏报。

## Verification

`cargo check --locked -p bridge-tools --bin python-residual` 与 `cargo test --locked -p bridge-tools` 验证独立工具包；普通运行打印残留清单。[Rust 运行链切换](../process/2026-12-30-rust-runtime-cutover.md)后，`--strict` 对干净工作树返回零，发现任一源文件或调用时返回非零。边界检查验证 workspace 依赖方向和工具包叶节点约束。
