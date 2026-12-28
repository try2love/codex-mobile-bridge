# Agent Note: Python 模块边界检查与回归迁移至 Rust

Status: implemented

## Problem

过渡期仓库仍保留 `bridge/` 下的 Python 模块，其跨层依赖方向（`platform-upward`、`implementation-upward`、`provider-peer`）及符号级历史例外清单 `docs/architecture/dependency-exceptions.json` 原本由 `scripts/check-boundaries.py` 和 `tests/test_module_boundaries.py` 通过 Python `ast` 检查。若继续保留 Python 脚本与 `package.json` 的 `python3 -B scripts/check-boundaries.py` 调用，门禁本身仍依赖 Python 解释器；若直接跳过或放宽仍在使用模块的导入检查，则会在迁移过渡期失去架构边界保护。

## Decision

在独立维护工具包 `bridge-tools` 中新增 `rust/tools/src/bin/check-boundaries.rs`（实现拆分于 `rust/tools/src/bin/check_boundaries/{lexer,parser,rules}.rs`），并将回归测试迁移至 `rust/tools/tests/check_boundary_rules.rs`；同时把 `package.json` 的 `test:boundaries` 更新为 `cargo run --locked -p bridge-tools --bin check-boundaries`，移除已被等价替代并对比验证的 `scripts/check-boundaries.py` 与 `tests/test_module_boundaries.py`。

`check-boundaries` 使用纯 Rust 词法与递归下降 Python 3 语法解析器（仅依赖 `bridge-tools` 既有锁定的 `anyhow`、`serde`、`serde_json` 与 `std`，测试使用 `tempfile`），在不启动 Python 解释器、不导入被检模块、不修改共享 Cargo 锁的前提下解析 `bridge/**/*.py`：

- 覆盖 `import`、`from ... import` 任意层级相对导入、括号多行导入、`importlib` 模块别名、`from importlib import import_module` 函数别名、`__import__`，以及嵌套在默认参数、推导式、装饰器、f-string 表达式与复合语句中的字符串字面量动态导入（含相邻字面量隐式拼接，排除 `bytes` 字面量、注释与普通字符串文本）。
- 对语法错误、缩进不匹配、未闭合括号或字符串、越界相对导入均保持 fail-closed，直接返回非零错误，不静默跳过任何模块。
- 完整保留 `platform-upward`、`implementation-upward`、`provider-peer` 三条边界规则及 `docs/architecture/dependency-exceptions.json` 的唯一边与非空原因校验；新增违规或残留失效例外均以相同诊断格式返回非零退出码。

与既有决定的关系：
- 部分取代 [浏览器回归与显式模块依赖检查](2026-10-28-regression-and-dependency-gates.md) 中的 Python AST 检查执行入口，保留其全部边界规则与精确例外生命周期语义。
- 遵循 [Rust 工具包与 Python 残留审计](../architecture/2026-12-24-rust-python-residual-audit.md) 的 `bridge-tools` 叶节点隔离边界，不向业务 crate 暴露维护工具依赖。

## Alternatives considered

### 引入外部 Rust Python 解析 crate

`rustpython-parser` 或 `ruff_python_parser` 具备现成 Python AST，但当前离线工作区缓存与 `Cargo.lock` 均未收录上述依赖，且 `scripts/check-rust-boundaries.cjs` 显式锁定了 `bridge-tools` 的外部依赖白名单。在禁止联网安装且不争用共享 Cargo 锁的约束下，内置基于 `std` 的词法与递归下降语法解析器可直接离线构建并满足叶节点白名单。

### 使用行级正则或简化词法扫描提取导入

正则或浅层行扫描实现更短，但会把多行三引号字符串中的示例代码误判为真实导入，或遗漏括号跨行导入、f-string 内嵌表达式调用、相邻字符串拼接及 `importlib` 别名绑定，且无法在语法损坏时 fail-closed。完整词法（含缩进栈、括号深度与 f-string 嵌套表达式）加递归下降 AST 解析才能与原 `ast.parse` 保持一致。

### 保留 `scripts/check-boundaries.py` 作为兼容包装器

保留 Python 包装器仍会被 `python-residual --strict` 计为残留 `.py` 文件，也未真正消除解释器入口。由于 `package.json` 的 `test:boundaries` 是统一门禁脚本，直接切换为 `cargo run --locked -p bridge-tools --bin check-boundaries` 即可在不保留 Python 文件的前提下维持原有检查入口。

## Consequences

`npm run test:boundaries` 与 `cargo test --locked -p bridge-tools --test check_boundary_rules` 不再依赖 Python 解释器即可对过渡期现存 `bridge/**/*.py` 执行完整边界门禁；当后续 `bridge/` 下所有 Python 模块全部迁出并清空例外清单后，该过渡期解析器可随 `dependency-exceptions.json` 一并退役。代价是 `bridge-tools` 内维护了一套面向 Python 3 语法的词法/语法解析代码；若过渡期新增极端 Python 语法扩展且解析器未覆盖，工具会显式报错失败而非漏检。

此外，`docs/architecture/dependency-exceptions.json` 中此前 WSL 精简改动遗留的 2 条失效历史例外（`bridge/features/endpoints/wsl.py -> bridge.app.service.validate_form` 与 `bridge/features/endpoints/wsl_features.py -> bridge.app.lifecycle.private_json`）已同步移除，`npm run test:boundaries` 与 `test_repository_has_no_new_or_obsolete_exceptions` 均以退出码 `0` 通过。

## Verification

- 在移除旧脚本前，使用原 `scripts/check-boundaries.py` 的 `ast.parse` 基线与 `check-boundaries` 二进制对当前 `bridge/` 全部 308 个 `.py` 模块逐文件、逐行号比对提取出的 `(lineno, dependency)` 集合，差异为 `0`；全仓库 770+ 个 `.py` 文件语法解析全部通过。
- 执行 `cargo clippy --locked --offline -p bridge-tools --bin check-boundaries --test check_boundary_rules -- -D warnings`：零警告通过。
- 执行 `cargo test --locked --offline -p bridge-tools --test check_boundary_rules` 与 `npm run test:boundaries`：相对导入/别名/动态导入、跨 provider 规则与平台依赖放行、新增违规与失效/重复/空原因例外拒绝、f-string/多行拼接/语法错误 fail-closed、全仓库 Python 文件解析及仓库零失效例外门禁共 6 项独立测试全部通过（退出码 `0`）。
- 执行 `node scripts/check-rust-boundaries.cjs` 与 `npm run verify-notes`：确认 `bridge-tools` 叶节点边界和决策笔记树/格式校验通过。
