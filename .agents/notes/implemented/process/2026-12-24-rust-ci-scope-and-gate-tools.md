# Agent Note: CI 改动范围分类与结果门禁工具迁移至 Rust

Status: implemented

## Problem

`.github/workflows/tests.yml` 的 `change-scope` 作业依赖 `scripts/ci-test-scope.py`（通过 `runpy` 动态加载 `scripts/ci-mobile-scope.py` 的 `changed_paths`）选择 PR 检查项，`desktop-tests` 汇总门禁又通过内联 `python3 - <<'PYTHON'` 调用 `verify_results(scope, results)` 校验各作业结果。移除 Python 运行时后，上述两处 CI 入口与 `tests/test_ci_mobile_scope.py`、`tests/test_ci_test_scope.py` 均无法脱离 Python 解释器执行；同时仓库引入根工作区 `Cargo.toml`、`Cargo.lock` 与 `rust/**` 后，`scripts/ci-android-build.sh`、`mobile.yml` 及 `mobile-update-tests` 均依赖 `bridge-tools` 编译，若 `ci-mobile-scope` 不覆盖 Rust 工作区路径，工具包或锁文件变更可能漏跑移动端编译校验。

## Decision

在独立维护工具包 `bridge-tools` 中新增 `rust/tools/src/bin/ci-mobile-scope.rs` 与 `rust/tools/src/bin/ci-test-scope.rs`，共用 `rust/tools/src/bin/ci_scope/mod.rs` 的 Git 差异读取与 UTF-8 输出追加实现，并移除已被完整替代的 `scripts/ci-mobile-scope.py`、`scripts/ci-test-scope.py`、`tests/test_ci_mobile_scope.py` 与 `tests/test_ci_test_scope.py`。

- **Git 差异与零基线语义**：`ci_scope::changed_paths` 要求 `HEAD_SHA`（或 `--head`）为精确 40 位十六进制提交哈希，非法值直接报错退出；当 `BASE_SHA`（或 `--base`）缺失、非 40 位十六进制或为全 `0` 哈希时执行 `git ls-tree -r --name-only -z <head>` 覆盖整棵树，否则执行 `git diff --no-renames --name-only -z <base> <head>`，确保删除或重命名受保护源码时原路径仍参与分类。
- **移动端与 PR 检查保守分类**：`ci-mobile-scope` 保留原有文件与前缀集合（含 `scripts/ci-mobile-scope.py` 历史删除路径兼容），并将 `Cargo.toml`、`Cargo.lock` 与 `rust/**` 纳入触发范围，继续输出 `mobile=true|false` 及 `GITHUB_OUTPUT`。`ci-test-scope` 完整保留 `backend`、`ui`、`frontend`、`browser`、`android`、`ios`、`mobile_update` 七项检查的选择规则、`EVENT_NAME != pull_request` 非 PR 全量模式、根级与 `docs/`、`.agents/notes/` 下 `.md` 文档豁免，以及 `GITHUB_OUTPUT` 和 `GITHUB_STEP_SUMMARY` 输出格式；对 `Cargo.toml`、`Cargo.lock` 与 `rust/**`（含 `rust/` 下 Markdown 与子包配置）显式执行全量检查选择，不放宽任何既有路径门禁。
- **汇总门禁子命令与工作流去内联 Python**：`ci-test-scope --verify-needs` 读取 `NEEDS_JSON`，要求 `change-scope.result == "success"` 且七项 `outputs` 均为精确布尔字符串 `"true"` 或 `"false"`，随后调用 `verify_results` 校验每个选中作业（及保留分支保护矩阵名的 `backend -> test` 哨兵作业）必须为 `"success"`、未选中普通作业必须为 `"skipped"`，拒绝失败、取消、空值或意外执行。`.github/workflows/tests.yml` 的 `change-scope` 与 `desktop-tests` 统一切换为安装 `dtolnay/rust-toolchain@stable` 后运行 `cargo run --locked --quiet -p bridge-tools --bin ci-test-scope`（及 `-- --verify-needs`），消除 `desktop-tests` 中的内联 `python3` 脚本；尚未迁完的 `test` 与 `cloud-transport` 后端测试步骤保持原覆盖不变。
- **单测与工作流结构回归迁移**：原 `tests/test_ci_mobile_scope.py` 与 `tests/test_ci_test_scope.py` 的全部场景（合成 Git 仓库重命名/删除/零基线/非法提交拒绝、纯 CSS 跳过后端与原生编译、平台与混合改动组合、未知路径与依赖保守全量、门禁状态矩阵、`tests.yml` 的 `change-scope`/`desktop-tests` 命令接线及 `test` 矩阵哨兵步骤条件检查）均迁入两个二进制的 `#[cfg(test)]` 单测，并对 Windows 检出的 `\r\n` 换行做归一化后再解析工作流文本。

关联历史决定：
- 延续 [按 PR 改动范围选择校验](2026-11-09-pr-check-selection.md) 的路径分类边界、分支保护 `test` 矩阵哨兵及 `desktop-tests` 严格汇总语义，将其执行入口与门禁脚本从 Python 迁移到 `bridge-tools`。
- 遵循 [Rust 工具包与 Python 残留审计](../architecture/2026-12-24-rust-python-residual-audit.md) 的叶节点隔离约束，不修改根 `Cargo.toml`、`Cargo.lock`，也不向业务 crate 暴露维护工具代码。

## Alternatives considered

### 按 `rust/` 子包拆分 `ci-mobile-scope` 与 `ci-test-scope` 触发范围

按 `rust/gateway`、`rust/desktop`、`rust/tools` 等子目录细分检查集可以减少纯桌面或纯后端 Rust PR 触发移动端与全量检查的次数。但当前 `scripts/ci-android-build.sh`、`mobile.yml` 与 `tests.yml` 的 `mobile-update-tests` 均通过根工作区编译并调用 `bridge-tools`，根 `Cargo.toml`、`Cargo.lock` 及工作区成员变更会影响 `cargo --locked` 解析与工具编译，而 `rust/desktop`、`rust/gateway` 又同时关联前端、浏览器与后端契约；在工作流未拆分独立 Rust 子包缓存与矩阵门禁前，细分子目录存在漏跑风险，因此对 `rust/**`、`Cargo.toml`、`Cargo.lock` 统一保持保守分类。

### 在两个二进制中分别维护独立的 Git 差异读取逻辑或导出 `bridge-tools` 库目标

复制 `changed_paths` 可省去子模块文件，导出 `lib.rs` 则可作为公共库供多二进制复用。但复制会让 40 位 SHA 校验、`--no-renames` 参数与零基线回退分叉，而新增库目标容易弱化 `scripts/check-rust-boundaries.cjs` 对 `bridge-tools` 作为纯工具叶节点的隔离表达；使用 `rust/tools/src/bin/ci_scope/mod.rs` 私有子模块即可在不改动 `Cargo.toml` 的前提下让两个二进制共享同一份差异读取与文件追加实现。

## Consequences

`tests.yml` 的 `change-scope` 与 `desktop-tests` 门禁不再依赖 Python 解释器或 `runpy` 动态脚本加载，原 4 个 Python 脚本与测试文件从仓库移除，由 `cargo test --offline -p bridge-tools --bin ci-mobile-scope --bin ci-test-scope` 提供编译期类型检查与离线单测保护。代价是 `change-scope` 与 `desktop-tests` 在 Ubuntu runner 上需先安装稳定版 Rust 工具链并编译 `bridge-tools`；此外 `rust/**`、`Cargo.toml` 与 `Cargo.lock` 的 PR 改动在当前阶段会保守触发完整检查集，待后续后端与测试工作流完全迁出 Python 并明确子包边界后再评估细化条件。

## Verification

- 执行 `cargo test --offline -p bridge-tools --bin ci-mobile-scope --bin ci-test-scope`：`ci-mobile-scope` 3 项单测与 `ci-test-scope` 7 项单测全部通过。
- 执行 `cargo clippy --offline -p bridge-tools --bin ci-mobile-scope --bin ci-test-scope --tests -- -D warnings` 与 `rustfmt --edition 2024 --check`：零警告、零格式差异通过。
- 使用当前工作树 `HEAD` 与合成 `GITHUB_OUTPUT`、`GITHUB_STEP_SUMMARY`、`NEEDS_JSON` 实测 `ci-mobile-scope`、`ci-test-scope` 及 `ci-test-scope --verify-needs` CLI 入口，确认输出内容、门禁放行及非法输入非零退出行为符合契约。
- 执行 `node --test tests/release-assets.test.cjs`、`node scripts/check-rust-boundaries.cjs` 与 `npm run verify-notes`：工作流 YAML 解析、`bridge-tools` 叶节点依赖边界及决策笔记校验全部通过。
