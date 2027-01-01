# Agent Note: Rust/Tauri 正式产品身份与资料迁移

Status: proposed

## Problem

Rust/Tauri Windows 候选包使用正式 Electron 产品身份 `package.json` 中的 `build.appId` `io.github.try2love.codexmobilebridge` 与产品版本 `2.2.3`；静态 `tauri.conf.json` 仍保留预览默认值，尚未被其他构建入口覆盖。Rust 主资料根已固定为独立 namespace，不随 Tauri bundle identifier 变化。正式 Windows 发布仍要求安装器、签名更新 manifest、稳定资产名与历史升级验收；当前 Rust ZIP 不能直接代替这些契约。

## Proposal

[Rust 运行链切换](../../implemented/process/2026-12-30-rust-runtime-cutover.md)只改变构建和发布输入。实际安装、升级和资料恢复仍须满足本篇条件。

打包时由可执行文件在初始化 WebView、运行时和资料前输出编译后的 Tauri 产品身份与版本。打包器与根产品元数据逐项比较，防止复用以前构建的程序时只更新外层清单。Linux 桌面与 macOS 使用同一份参数来源，Linux CLI 和助手各用自身版本。原版更新页在明确点击下载时可以复用已验签的渠道候选，下载授权仍与安装授权分开。

以现有 `package.json` 的正式 `build.appId` 作为 Tauri bundle identifier，并以 `package.json.version` 作为产品版本唯一来源；Cargo workspace/crate 的 `0.1.0` 保持 Rust crate 版本，不伪装成桌面产品版本。Rust Linux remote helper 继续以自身协议/二进制版本标识，不因桌面应用产品版本变化而推断协议兼容。

Rust profile 根固定为 `local_data_dir()/org.codexmobilebridge.rust.preview/rust-gateway`，不从 Tauri bundle identifier 推导；当前预览与后续正式 bundle 共用同一 Rust profile 和单写者边界，因此产品 app id 变化不迁移、复制、拆分或覆盖这棵目录。该路径名虽保留 `preview` 兼容 namespace，但它是持久资料身份，不等同 bundle/release 身份。Rust profile 与旧 Electron/Gateway `dataDir` 继续隔离；Electron 只沿用现有 `bridge-location.json` 基础 Profile 字段迁移规则。Tauri/WebView 自有本机缓存若因 bundle id 变化而迁移，只能单独确认其字段范围，不得把它当作主 Rust profile 或让它持有账号秘密。

固定路径解析已在 `rust/desktop/src/profile_path.rs` 实现；Tauri 启动使用本机 `local_data_dir()` base，合成路径测试验证 profile root 不随 bundle identifier 变化。Windows 候选打包已通过 `TAURI_CONFIG` 注入产品 identifier/version，并写入 v6 package manifest；v5 manifest 与 transaction v1 继续兼容，新的安装 transaction v2 分开记录产品/helper 版本。桌面 `update.current` 快照现在也从根 `package.json.version` 注入的 `BRIDGE_PRODUCT_VERSION` 读取，不依赖 Cargo crate 版本；详见[Windows Rust 候选产品元数据决定](../../implemented/process/2026-12-22-windows-rust-package-metadata-versions.md)。正式 installer/updater/release workflow 与 macOS/Linux 构建入口仍未完成接线。

在任何正式候选构建前，profile root resolver 必须固定该 namespace 并通过 synthetic base path 回归证明不随 app id 变化；真实用户根路径不作为测试输入。正式安装替换仍由现有逐文件 hash 事务保护二进制安装目录，profile root 不在 app 安装树内，不由安装器清理。若将来确需更改 Rust profile namespace，必须另立 Rust-to-Rust 完整迁移协议，涵盖当前 writer 排他、marker、DPAPI、SQLite/WAL、Journal、SSH/WSL targets、Harness/ZCode 状态、staging 崩溃恢复、target 冲突及源码 rollback，不可用当前 Electron 基础 Profile importer 或只复制 `profile.json` 代替。

产品身份/版本和 profile namespace 须分别注入 Tauri compile/package：Windows 候选使用产品 identifier、产品版本与独立 helper 版本，并共享固定 Rust profile namespace。当前 v6 Windows manifest 记录 identifier、产品版本、helper 版本、平台/架构和文件摘要；来源 commit、crate/helper 独立 provenance 字段及正式 release manifest 仍待补齐。候选阶段只生成隔离 artifact，不替换正式 release artifact，不发布、不推送，也不让旧更新器安装 Tauri ZIP。

本提案接续[Windows Rust 预览打包入口](../../implemented/process/2026-12-21-windows-local-rust-package-entrypoint.md)、[Rust Windows 预览 artifact workflow](../../implemented/process/2026-12-22-windows-rust-preview-artifact-workflow.md)、[Windows Electron Profile 到 Rust 资料迁移](../../implemented/architecture/2026-12-20-rust-desktop-profile-migration.md)和[桌面命令宿主边界](../../implemented/architecture/2026-12-20-rust-desktop-command-host.md)。当前 Rust profile namespace 固定规则已落地在[Profile 迁移决定](../../implemented/architecture/2026-12-20-rust-desktop-profile-migration.md)；本提案仍负责正式 bundle/product version 与 Windows 安装、签名更新链的完整接线，候选证据完成前不改正式 release。

原版更新页已接入[独立的 Rust 签名下载](../../implemented/architecture/2026-12-25-rust-tauri-signed-downloads.md)。签名只绑定下载用途，正式安装和跨版本覆盖仍在本提案验收范围。

Windows 安装候选复用现有 NSIS 产品身份和安装目录约定。打包器只接收当前 Rust 构建中经过核验的六个载荷文件，独立工程限定编译配置和卸载行为。构建后拆开 Setup 验证实际内嵌文件，与同次 ZIP 的清单逐项比对。旧安装存在时先保留原安装和资料，正式覆盖需要跨版本事务证据。安装和卸载登记测试在一次性 Windows 环境执行。

## Windows 已登记安装的升级和恢复

Rust 安装器在空目录首次安装结束时记录当前用户的产品标识、安装目录、版本、六个载荷摘要和卸载器摘要。升级、恢复及回滚须显式选择，并且只作用于本机当前用户的同一登记。开发目录和 ZIP [原位预览](../../implemented/process/2026-12-16-windows-rust-preview-installation.md)继续使用预览事务。旧包通过[历史升级验收](../../implemented/testing/2026-11-18-published-package-upgrade.md)核对发布来源。

Setup 在私有临时目录解出内嵌的 Rust 事务程序及待安装内容。只允许在原目录的同一卷上交换，交换前核对进程、路径、文件集合、摘要及卸载身份。先写入当前用户登记中的待办记录，再移动旧目录和新目录，核验新目录后更新显示版本和回执。恢复根据三处目录的实际内容判断已完成的步骤。回滚同样核验备份和当前安装，保留被换下的版本。用户资料独立于安装树。应用内下载仍须区分发布者签署的下载和安装权限。

## 同一提交的发行准备

沿用[候选清单](../../implemented/process/2026-12-23-rust-candidate-update-metadata.md)和[桌面更新授权](../../implemented/architecture/2026-12-25-rust-tauri-signed-downloads.md)。`rust-only` 构建只取同次工作流的五份平台制品。Windows 归档与 Setup 在同一打包目录核对载荷后共同登记，Linux CLI 单独随附。普通构建提供离线组装，签名准备由维护者在现有发布工作流中显式选择。签署前固定版本标签对应的提交，下载授权覆盖桌面归档，安装授权另行绑定同版 Windows ZIP 与 Setup。Rust 客户端要从实际文件重建资产索引，核验全部目标和 Windows 安装授权。发布草稿仍须单独处理同名 Setup 和旧产品升级。

## Windows 历史包接入

已发布的 Electron 安装缺少 Rust 事务回执。官方 Windows x64 稳定版使用单独的 `--bridge-migrate` 入口。签名清单覆盖 ZIP，Setup 和额外的安装器助手分别按固定摘要核对。当前用户登记版本决定预期的完整目录和卸载器摘要。应用与旧网关均退出后才允许同卷交换。回滚复核原登记版本对应的旧目录及卸载器并恢复旧登记。[Windows 验证作业](../../implemented/process/2026-12-23-rust-windows-formal-validation-job.md)使用真实发布文件和随机登记，覆盖迁移及第一次改名后的恢复。正式产品登记下的安装、升级与签名发布仍需在干净环境验收。

## Alternatives considered

- 依据版本号或主程序名称识别旧包容易覆盖同版本的开发构建，也无法确认备份中的卸载器。要求完整发布树与已知基线一致会缩小可升级范围，每增加一个旧版本都要重新核对一组发布资产。

- 先运行旧卸载器能直接复用空目录安装，但旧安装身份可能属于另一套运行时，且失败后无法原样恢复卸载登记。先隔离验证 Rust 到 Rust 交换，保留旧产品的独立验收。直接用预览事务交换六个文件会将卸载器留在备份里，导致 Windows 的卸载入口失效。

- **保留 `org.codexmobilebridge.rust.preview` 作为长期正式 app id** — 最少改动且路径不变，但会把预览身份永久带入正式安装、更新、登录启动与系统应用登记，不能满足正式产品身份。
- **每次改 bundle identifier 都复制 Rust profile 到新路径** — 可以得到名称整齐的 data directory，但会增加崩溃恢复、WAL、DPAPI、rollback 与并行 writer 的高风险迁移面；当前没有需要重命名 profile path 的用户收益，因此固定现有 Rust namespace。
- **只复制 `profile.json` 或选择性导入已知文件** — 容易测试，但会漏掉 SQLite Journal、DPAPI login、SSH/WSL targets、Harness、ZCode 与将来新增的 Rust 状态；本提案不复制当前 Rust profile。
- **预览和正式 bundle 各自建立 profile** — 能隔离实验包，但在现有 Windows 预览已原位替换供用户测试后会分叉配置和回执；候选构建可用 synthetic profile 测试，正式安装继续固定 profile namespace。
- **把 Cargo workspace 版本整体改为桌面产品版本** — 表面上能令 Tauri 版本匹配，但会把所有 Rust crate、CLI/remote helper 的 API/协议版本与桌面发行版本耦合，因此两个版本域必须分离。
- **立即让正式 `desktop.yml` 产出 Rust ZIP** — 构建命令能切换，但会移除正式 `Setup.exe`、现有 updater 兼容包和 Windows 升级验收输入；须先完成 candidate installer/updater 与历史升级回滚验收。

## Acceptance criteria

- 产品 metadata 测试证明 Windows 候选 Tauri bundle identifier/version、manifest 与桌面运行时版本快照来自 `package.json`，而 crate/helper 版本保持独立；正式 release tag/updater manifest 仍须另验。
- Windows/macOS/Linux synthetic base path 测试证明 Rust profile root 始终使用固定 namespace，不随正式 app identifier/version 变化；测试不读取真实用户目录。
- 预览与正式 candidate manifest 分别记录 bundle identifier 和产品版本，且共享同一 Rust profile namespace；crate 与 helper 版本不被产品版本覆盖。
- Tauri WebView 本机缓存变化不影响主 Rust profile；如发现可持久化用户业务状态，再单独记录字段和迁移契约。
- Rust 不读取旧 Electron 的凭据、账号、绑定、会话/历史或通知数据；Windows Rust profile 不因本机正式/预览候选切换而自动复制或删除。
- 安装器、卸载/升级身份、签名更新 manifest、`desktop-Windows-x64` artifact 和 `Windows-x64-Setup.exe` 历史升级验收均有隔离测试证明后，才允许切正式 Windows workflow。
- macOS/Linux 的数据基路径/权限与 Tauri identity 另行验证；Windows 单平台结果不代表三平台完成。

## Risks

固定 namespace 会使正式包的资料目录名继续包含 `rust.preview`；这是为了在当前预览已原位安装后保证配置、DPAPI 与 SQLite owner 稳定，不能被产品 identity cleanup 顺手改名。Tauri WebView 本机缓存路径仍可能跟随 app id 改变，需确认其只包含可重建 UI 偏好，或另立明确迁移。签名更新 key 与正式 App ID 必须一致验证，不能在 Rust 候选流程里创建替代发布身份。
