# Agent Note: 正式桌面工作流中的 Rust Windows 验证作业

Status: implemented

## Problem

独立预览构建无法保证正式安装器与已验证的本机程序、远端助手和前端来自同一提交。

## Decision

`.github/workflows/desktop.yml` 增加 `rust-windows-helper` 与 `rust-windows` 两个作业。前者在 Ubuntu x64 生成并上传同次源码的 Linux x64 `bridge-remote` helper，后者在 Windows runner 下载 helper，执行 Rust boundary check、格式检查、workspace Clippy、workspace 测试、原版前端回归、Rust/Tauri Windows 打包、包合同测试和隔离安装事务恢复测试。该作业不安装 Python，不调用 PyInstaller、Electron 或旧 Gateway。

作业只在包含 Windows 构建的普通桌面构建选择中运行。现有 `package` 作业、签名 NSIS、正式 update manifest 和历史升级验收继续保持原契约，Rust job 产出独立的 `bridge-desktop-windows-x64-rust-build` artifact。这样先把 Rust 验收纳入正式工作流，再为后续 installer、updater 和 release artifact 迁移提供稳定证据。

该决定延续[手动 Windows Rust 预览 artifact 工作流](2026-12-22-windows-rust-preview-artifact-workflow.md)与[Windows Rust artifact CI](2026-12-19-rust-windows-artifact-ci.md)，并保留[Python 运行时残留审计](2026-12-19-python-runtime-residual-audit.md)列出的旧链退役边界。

## 本地主窗与隔离验收

Windows 启动时可能先出现一个没有标题的临时窗口。它能响应消息，但句柄和最终的 Tauri 主窗不同。验收脚本每次轮询刷新进程，使用 UI Automation 核验窗口所属进程和原版概览的项目主页、端口与启动按钮。项目主页须可用，两个服务按钮须禁用。关窗前再次识别控件，进程正常退出后等待本次 WebView2 子进程释放临时目录。只检查窗口响应会误关临时窗口，固定延迟也无法证明原版页面已渲染。

默认 CI 入口要求托管的空白用户环境。开发机上的 `npm run test:windows-app -- -CurrentProfile` 显式使用已有 Rust 配置，只在本机 Bridge 已关闭时运行。每轮检查配置、外观和旧日志的文件摘要。两种模式都将 WebView2 数据放进本次解包目录，普通用户的 Windows 已知目录仍由系统解析。

窗口提前退出时，WebView2 仍可能持有临时资料的文件锁。清理在退出时限内重新核验路径和链接，再重试文件删除。清理超时单独报告，启动或退出失败保留原始诊断。

## Verification

`scripts/smoke-rust-windows.ps1` 校验候选 ZIP 摘要，解包后连续启动两次。每轮检查主进程的 TCP 监听、直接子进程、主窗与退出码。查询失败或新增 Gateway 日志时验收失败。开发机 Windows x64 使用已有资料运行两轮均正常退出，三份文件摘要相同，直接子进程仅有 WebView2。托管作业另要求 Rust 资料、旧版 Electron 配置与默认 Codex 目录均不存在。

包含[当前协议账号事务](../architecture/2026-12-30-current-codex-account-runtime.md)的 `2.2.4` 候选 ZIP 摘要为 `eed6214460210578f7eb58cfbfbf107af9ddc9dbbac4a8e7f1f6e405dde80c6a`，实际产品标识为 `io.github.try2love.codexmobilebridge`，载荷没有 Python/Electron。该归档使用 `-CurrentProfile` 从解包目录再次完成两轮原版控件、禁用服务按钮、无监听和零码正常退出验证，既有三份资料文件摘要保持。账号写入另以完整 Codex `0.180.0` 的隔离原生测试验证，不把主窗启动当作账号操作验收。此结果只覆盖候选，不代表已替换安装、正式签名或旧用户升级。

`tests/windows-packaging-entrypoint.test.cjs` 增加静态合同，确认 Rust job 包含 helper 下载、workspace test、前端回归、Rust 打包和隔离安装测试，并且 job 自身没有 Python、PyInstaller、Electron 或 Gateway runtime 步骤。Windows job 使用现有 `scripts/package-rust-windows.ps1`、`tests/rust-windows-product-metadata.test.cjs` 和 `scripts/test-rust-windows-preview-install.ps1`。

Windows 作业通过 `-Installer` 将相同八个文件交给已有 NSIS 打包工具，其中包括[Hosted 同 stdio 组件](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)及其同 Cargo 版本清单。包清单使用格式 7，组件只接受当前固定协议；预览恢复仍精确识别旧格式 5/6 的六文件载荷。平台安装摘要支持旧六文件树与新八文件树，拒绝不完整组件和用户额外文件。解包检查载荷，再以临时产品标识运行 `scripts/test-rust-windows-installer.ps1`，检查空目录安装、非空目录和重复登记拒绝、按用户登记、升级、回滚、恢复、卸载和无关文件保留。NSIS 同时核验 SSH 与 Hosted 两条资源目录至安装根的链接边界，并只删除固定文件及空目录。当前本机结果位于 `.tmp/hosted-package-r47/`；不替代官方 Codex 初始化或实际用户覆盖。候选 Setup 与摘要只进入 Rust artifact，更新清单仍只识别 ZIP。正式覆盖与签名另见[产品身份提案](../../proposed/architecture/2026-12-22-rust-tauri-product-identity-profile-transition.md)。

NSIS 根据打包工程的包名选择更新缓存目录。仅替换产品标识和快捷方式时，测试安装器会写进原版缓存。Rust 工程使用独立包名，临时工程用随机 GUID 派生包名，安装前后核对旧缓存摘要。测试必须在独立缓存中找到与基线安装器一致的文件，清理前复核路径和摘要。保留旧版缓存可避免 Electron 回滚后读取测试安装器，代价是两条安装链各占一份磁盘空间。

## 旧版安装目录与中断恢复

Windows 作业下载官方稳定版 2.2.2 和 2.2.3 的更新清单、ZIP 和 Setup。脚本用仓库发布公钥核验清单及其绑定的 ZIP，再按该版本固定的发布资产摘要核验 Setup。核验器把 Setup 特有的 `resources/elevate.exe` 路径与摘要加入预期集合，分别比较 886 和 951 个文件与目录。卸载器从外层单独提取并固定摘要。测试仅从这些资产解包旧安装树。

当前用户必须明确选择 `--bridge-migrate`。安装工具按登记版本选择唯一的发布目录与卸载器摘要，要求无 Rust 回执。旧应用生成的普通 `debug.log` 可随目录备份，其内容摘要进入回执。升级前分别核验桌面程序和网关的实际进程路径。回滚按照回执中的版本复核备份，恢复旧版名称和版本后才移除 Rust 回执。测试使用临时登记，独立用户资料留在备份交换范围之外。独立的[应用内安装授权](../architecture/2026-12-25-rust-tauri-signed-downloads.md)仅适用于已登记的 Rust 版本。

同卷备份目录使用随机标识。原安装内的深层目录在第一次改名后可能超过 260 个 UTF-16 代码单元。直接把普通盘符路径交给 Windows 打开会报路径不存在，阻止再次核验。平台层仅对已通过本机绝对路径检查的长目录使用扩展路径，保留逐级身份、重解析点和文件句柄复核。恢复测试用已验收的两个版本重建第一次改名后的布局，要求回执、名称、版本和程序摘要均与正常迁移一致。名称写入与版本写入之间的中断同样使用待办记录恢复，避免重复交换。

本地验证包括 workspace `cargo test --locked --offline`、strict Clippy、前端回归、Windows x64 隔离安装以及 Linux x64 helper 包校验。使用 2.2.4 候选载荷和最新安装事务工具分别迁移官方 2.2.2、2.2.3，验证登记版本与目录交叉错配拒绝、未知附加文件拒绝、首次改名后恢复、修改备份拒绝和完整回滚。结果在 `.tmp/windows-published-migration/` 的 `v2.2.2.log` 与 `v2.2.3.log`。安装事务工具的三个单测与 strict Clippy 通过。GitHub runner、正式产品登记及线上签名更新待验收。

## Alternatives considered

按文件名跳过安装器专有程序可以消除 ZIP 比对差异，却允许任意内容随同名文件进入备份。固定单一版本的文件集和摘要会增加历史版本维护成本，但能拒绝文件增删、内容变化和未知构建。把测试放在更短的目录能绕开路径错误，无法覆盖用户安装目录改名后的真实故障。

独立的安装事务测试可以复现崩溃恢复，但无法发现窗口关闭后进程继续运行。按窗口标题查找容易受界面语言和同名进程影响，因此通过本次启动的进程对象查找主窗并请求正常关闭。系统监听表查询必须成功，避免把权限错误误当作没有监听。

直接把现有 `package` job 的 Windows 分支改成 Rust ZIP，会立即移除正式 NSIS、签名和旧 update manifest 输入，破坏历史升级验收，因此暂不采用。继续只保留手动 `windows-rust-preview.yml` 无法让正式桌面 workflow 记录 Rust 验证结果，因此增加同一 workflow 内的独立验证 job。把 helper 交给 Windows runner 自行交叉构建会混入目标平台工具链与路径差异，继续由 Ubuntu x64 job 生成并通过 artifact 传递。

## Consequences

按[Rust 运行链切换](2026-12-30-rust-runtime-cutover.md)，正式组装只消费本次 Windows 作业的 Rust 制品。安装器的历史版本识别、事务备份及异常恢复仍需独立验收。
