# Agent Note: Rust 发布来源校验、产物隐私扫描与下载统计工具

Status: implemented

## Problem

产品官网下载统计、已发布旧包升级验收准备、桌面构建产物复用与压缩产物隐私扫描依赖四个 Python 工具，以及预览补丁工作流、本地 Mac 预览导入与升级冒烟脚本中的内联 Python。移除 Python 运行时后，站点构建、签名前候选提交门禁、桌面包复用与嵌套压缩包路径泄露检查都会失效；若简化或合并差异白名单、跳过归档摘要校验或把未签名元数据放宽到可变分支，就会削弱发布来源证明与安装边界。

## Decision

`bridge-tools` 提供四个独立二进制：`build-download-stats`、`prepare-upgrade-acceptance`、`reuse-desktop-artifacts` 与 `check-artifact-privacy`，共享 GitHub API 调用与提交白名单校验逻辑放在 `rust/tools/src/bin/release_guard/`。

- **GitHub API 与凭据隔离**：`release_guard/github.rs` 校验 `owner/repository` 双段标识符，通过 `curl --proto =https -H @-` 从标准输入注入 `Authorization: Bearer`，子进程环境显式移除 `GH_TOKEN`，拒绝含换行的令牌且已认证元数据请求不跟随重定向。官方基线资产下载使用独立无令牌 HTTPS 请求，要求资产 `browser_download_url` 精确匹配固定仓库 tag 下载路径且无同名重复项。
- **升级验收来源与基线准备**：`prepare-upgrade-acceptance` 固定基线祖先提交 `4fff15109d6a67d88e42c9577a76db5f843e0ea8`、冻结产品版本 `2.2.3` 与八个官方基线（`2.2.1` 至 `2.2.3-preview.4`）。来源差异使用 `git diff --no-renames --name-only -z <from> <to> --` 检查重命名两侧，防止目标路径在白名单内时掩盖产品文件删除；`diff` 与 `preview-diff` 子命令供 `import-preview-local-mac.cjs` 和 `preview-patch-assets.yml` 复用同一份 `acceptance-files.txt` 非产品路径白名单（仅 `preview-diff` 额外允许 `RELEASE_NOTES.md`），`matrix` 子命令生成 `upgrade-acceptance.yml` 平台矩阵，`intel` 子命令提供固定 40 位 SHA、检出一致性与版本门禁。`WINDOWS_NATIVE_ONLY` 仅在 `SOURCE_ONLY=true`、Windows 构建且 `GITHUB_ACTIONS=true`、`RUNNER_ENVIRONMENT=github-hosted` 时允许单个成功的 `package (windows-latest, x64)` 作业通过。非 `SOURCE_ONLY` 模式下载每个基线的 `SHA256SUMS.txt`、`bridge-update.json` 及平台安装包（Windows 对指定五个基线同时下载 NSIS `.exe` 与 `.zip`），逐文件核对 SHA-256 后写出 `release.json` 与 `provenance.json`。
- **桌面产物复用**：`reuse-desktop-artifacts` 校验源提交与当前 `HEAD` 均为精确 40 位小写十六进制 SHA 且无白名单外差异，核验上游 `.github/workflows/desktop.yml` 运行及对应原始打包作业成功（`desktop-macOS-arm64` 兼容 `macos-26` 与历史 `macos-15` 作业名，拒绝 `reuse (...)` 作业自引用），验证构件未过期、大小非零、归属同一运行与提交且 `sha256:` 摘要匹配下载后的 ZIP 字节。解包只枚举成员并按精确审查文件名流式写出到新建文件（`create_new`），兼容平铺桌面包与含 `vnt/bridge-vnt-source.tar.gz` 的嵌套包；平铺包缺省对应源码时从同一运行获取 `vnt-source-<platform>` 构件并独立校验摘要与唯一成员。
- **嵌套归档隐私扫描**：`check-artifact-privacy` 采集仓库检出目录、构建者主目录及 `GITHUB_WORKSPACE`、`RUNNER_TEMP`、`CARGO_HOME`、`RUSTUP_HOME`、`CMB_CLOUD_RUST_SYSROOT`、`CARGO_TARGET_DIR` 的本机分隔符与 POSIX 斜杠尾缀形式，同时匹配 UTF-8 与 UTF-16LE 字节序列。仅当 `GITHUB_ACTIONS=true` 且 `RUNNER_ENVIRONMENT=github-hosted` 时，将通用托管 runner 主目录与临时目录归入 `publicRunnerPaths`，检出目录与 `CARGO_TARGET_DIR` 命中仍记入 `findings` 并返回非零退出码。ZIP 与 `.tar`/`.tar.gz`/`.tgz` 递归扫描最多 8 层，通过标准输出逐成员读取字节，不在磁盘展开归档成员路径，报告只记录相对成员链与路径类别，不回显敏感路径文本。
- **站点统计与升级冒烟去 Python**：`build-download-stats` 统计六个平台已发布、非草稿且 `state=uploaded` 的安装包与源码包下载次数，按资产 ID 去重并在资产数达到 100 时分页拉取资产列表，负值或非整数计数直接报错，不静默输出 0。`pages.yml`、`upgrade-acceptance.yml`、`preview-patch-assets.yml`、`preview4-desktop-assembly.yml` 与 `import-preview-local-mac.cjs` 切换至上述 Rust 二进制；`smoke-published-upgrade.cjs` 直接以 `windowsVerbatimArguments` 执行已校验路径的 NSIS `/S /D=` 安装并按 `web/assets.json` 计算 `/activity.js` SHA-256，`smoke-update-controller.cjs` 改用系统 `tar`/`zip` 生成夹具包。

关联历史决定：[已发布旧包的手动覆盖升级与回滚验收](../testing/2026-11-18-published-package-upgrade.md)保留官方基线清单、同版补丁摘要区分与托管环境限制；[Rust 工具包与 Python 残留审计](../architecture/2026-12-24-rust-python-residual-audit.md)规定 `bridge-tools` 作为独立维护工具叶节点。

## Alternatives considered

### 在工作流与辅助脚本中改写为内联 Node 脚本

工作流已安装 Node，内联脚本可省去首次编译 `bridge-tools`。但来源白名单、归档成员流式校验、UTF-16LE 隐私字节扫描与八基线摘要验证会分散在 YAML 与多个 `.cjs` 脚本中，无法共享同一份编译期白名单与离线 Rust 单元测试，也会让 `desktop.yml`、`mobile.yml` 等后续工作流继续各自维护重复门禁逻辑。

### 引入第三方 Rust 归档与 HTTP 客户端依赖

使用专用 ZIP/tar/HTTP crate 可减少对系统命令的调用。但 `bridge-tools` 约束优先复用工作区既有依赖并保持叶节点最小依赖面；通过系统 `curl`、`gh`、`git`、`tar` 与 `unzip` 配合事前 SHA-256 校验、`--` 参数分隔及 `stdout` 单成员流式读取，在不改动 `Cargo.lock` 的前提下即可阻止路径穿越、符号链接落地与令牌参数暴露。

## Consequences

`pages.yml`、`upgrade-acceptance.yml`、`preview-patch-assets.yml`、`preview4-desktop-assembly.yml`、`release.yml` 与 `windows-rust-preview.yml` 不再包含 Python 步骤或解释器调用，对应的四个 Python 工具脚本与三个 Python 单测文件已移除。运行这些工具的构建机需具备 `git`、`curl`、`tar`（非 Windows 环境检查 ZIP 另需 `unzip`，桌面构件复用下载需 `gh`）。

`.github/workflows/desktop.yml`、`.github/workflows/mobile.yml`、`.github/workflows/tests.yml`、`scripts/ci-android-build.sh` 与 `scripts/ci-harmony-build.py` 中涉及已移除的 `prepare-upgrade-acceptance`、`reuse-desktop-artifacts`、`check-artifact-privacy`、`test_published_upgrade`、`build_dependencies`、iOS/移动端回归驱动以及 `mobile.yml` 内联 Intel 来源检查的命令行，已在跨组集成阶段统一切换为 `cargo run --locked --quiet -p bridge-tools --bin <tool>`。

## Verification

- 在 `refactor/rust-tauri` 工作树对四个二进制逐个执行 `cargo clippy --offline --locked -p bridge-tools --bin <name> -- -D warnings` 与 `cargo test --offline --locked -p bridge-tools --bin build-download-stats --bin prepare-upgrade-acceptance --bin reuse-desktop-artifacts --bin check-artifact-privacy`：17 项 Rust 单元测试全部通过，覆盖六平台资产计数、分页与异常计数拒绝、40 位 SHA 与基线祖先门禁、非产品路径差异白名单、Windows 原生局部作业特例、29 次合成官方基线下载与摘要不匹配拒绝、桌面复用覆盖参数与嵌套/独立 VNT 源码包校验，以及 UTF-8/UTF-16LE 与嵌套 `.tar.gz -> .zip -> .so` 隐私路径检测。
- 以合成输入实测四个 CLI 入口：`build-download-stats --input` 生成 7 个公开徽章与汇总 JSON；`check-artifact-privacy --report` 输出零敏感文本的结构化报告；`prepare-upgrade-acceptance -- diff` 与 `matrix` 验证本地 `HEAD` 与 `GITHUB_OUTPUT` 矩阵输出。
- 运行 `node --test tests/published-upgrade.test.cjs tests/update-smoke-contract.test.cjs tests/preview-hotfix.test.cjs tests/preview-local-mac.test.cjs tests/release-assets.test.cjs tests/rust-update-manifest.test.cjs`：69 项 Node 测试全部通过。未连接真实 GitHub API、未读取真实签名私钥，也未在宿主机执行真实安装包安装。
