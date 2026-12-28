# Agent Note: 正式桌面工作流中的 Rust Windows 验证作业

Status: implemented

## Problem

Windows Rust/Tauri 已有独立预览 workflow 和本机安装验收，但正式 `desktop.yml` 只有 Electron/Python package job。每次正式桌面工作流运行时，Rust Windows 包、无 Python 运行时、随包 helper 和隔离安装事务都没有成为同一工作流的可见验证结果。

## Decision

`.github/workflows/desktop.yml` 增加 `rust-windows-helper` 与 `rust-windows` 两个作业。前者在 Ubuntu x64 生成并上传同次源码的 Linux x64 `bridge-remote` helper，后者在 Windows runner 下载 helper，执行 Rust boundary check、格式检查、workspace Clippy、workspace 测试、原版前端回归、Rust/Tauri Windows 打包、包合同测试和隔离安装事务恢复测试。该作业不安装 Python，不调用 PyInstaller、Electron 或旧 Gateway。

作业只在包含 Windows 构建的普通桌面构建选择中运行。现有 `package` 作业、签名 NSIS、正式 update manifest 和历史升级验收继续保持原契约，Rust job 产出独立的 `desktop-Windows-x64-rust` artifact。这样先把 Rust 验收纳入正式工作流，再为后续 installer、updater 和 release artifact 迁移提供稳定证据。

该决定延续[手动 Windows Rust 预览 artifact 工作流](2026-12-22-windows-rust-preview-artifact-workflow.md)与[Windows Rust artifact CI](2026-12-19-rust-windows-artifact-ci.md)，并保留[Python 运行时残留审计](2026-12-19-python-runtime-residual-audit.md)列出的旧链退役边界。

## 本地主窗与隔离验收

Windows 启动时可能先出现一个没有标题的临时窗口。它能响应消息，但句柄和最终的 Tauri 主窗不同。验收脚本每次轮询刷新进程，使用 UI Automation 核验窗口所属进程和原版概览的项目主页、端口与启动按钮。项目主页须可用，两个服务按钮须禁用。关窗前再次识别控件，进程正常退出后等待本次 WebView2 子进程释放临时目录。只检查窗口响应会误关临时窗口，固定延迟也无法证明原版页面已渲染。

默认 CI 入口要求托管的空白用户环境。开发机上的 `npm run test:windows-app -- -CurrentProfile` 显式使用已有 Rust 配置，只在本机 Bridge 已关闭时运行。每轮检查配置、外观和旧日志的文件摘要。两种模式都将 WebView2 数据放进本次解包目录，普通用户的 Windows 已知目录仍由系统解析。

窗口提前退出时，WebView2 仍可能持有临时资料的文件锁。清理在退出时限内重新核验路径和链接，再重试文件删除。清理超时单独报告，启动或退出失败保留原始诊断。

## Verification

`scripts/smoke-rust-windows.ps1` 校验候选 ZIP 摘要，解包后连续启动两次。每轮检查主进程的 TCP 监听、直接子进程、主窗与退出码。查询失败或新增 Gateway 日志时验收失败。开发机 Windows x64 使用已有资料运行两轮均正常退出，三份文件摘要相同，直接子进程仅有 WebView2。托管作业另要求 Rust 资料、旧版 Electron 配置与默认 Codex 目录均不存在。

`tests/windows-packaging-entrypoint.test.cjs` 增加静态合同，确认 Rust job 包含 helper 下载、workspace test、前端回归、Rust 打包和隔离安装测试，并且 job 自身没有 Python、PyInstaller、Electron 或 Gateway runtime 步骤。Windows job 使用现有 `scripts/package-rust-windows.ps1`、`tests/rust-windows-product-metadata.test.cjs` 和 `scripts/test-rust-windows-preview-install.ps1`。

Windows 作业通过 `-Installer` 将相同六个文件交给已有 NSIS 打包工具。解包检查载荷，再以临时产品标识运行 `scripts/test-rust-windows-installer.ps1`，检查空目录安装、非空目录和重复登记拒绝、按用户登记、卸载和无关文件保留。候选 Setup 与摘要只进入 Rust artifact，更新清单仍只识别 ZIP。正式覆盖与签名另见[产品身份提案](../../proposed/architecture/2026-12-22-rust-tauri-product-identity-profile-transition.md)。

NSIS 根据打包工程的包名选择更新缓存目录。仅替换产品标识和快捷方式时，测试安装器会写进原版缓存。Rust 工程使用独立包名，临时工程用随机 GUID 派生包名，安装前后核对旧缓存摘要。测试必须在独立缓存中找到与基线安装器一致的文件，清理前复核路径和摘要。保留旧版缓存可避免 Electron 回滚后读取测试安装器，代价是两条安装链各占一份磁盘空间。

## 旧版安装目录与中断恢复

Windows 作业下载 [v2.2.2](https://github.com/try2love/codex-mobile-bridge/releases/tag/v2.2.2) 的原版更新清单、ZIP 和 Setup。脚本先用仓库发布公钥核验清单及其绑定的 ZIP，再根据发布资产摘要核验 Setup。Setup 中只有 `resources/elevate.exe` 属于安装器额外载荷。核验器把该路径与固定摘要一并加入预期集合，逐项比较 886 个文件和目录。卸载器从外层单独提取并固定摘要。测试不启动旧应用、旧网关、旧安装器或旧卸载器。

当前用户必须明确选择 `--bridge-migrate`。安装工具只接受与上述版本、完整目录和卸载器匹配且无 Rust 回执的登记。旧应用生成的普通 `debug.log` 可随目录备份，其内容摘要进入回执。升级前分别核验桌面程序和网关的实际进程路径。回滚前复核备份，恢复旧版名称和版本后才移除 Rust 回执。测试使用临时登记，独立用户资料不参与交换。独立的[应用内安装授权](../architecture/2026-12-25-rust-tauri-signed-downloads.md)仅适用于已登记的 Rust 版本。

同卷备份目录使用随机标识。原安装内的深层目录在第一次改名后可能超过 260 个 UTF-16 代码单元。直接把普通盘符路径交给 Windows 打开会报路径不存在，阻止再次核验。平台层仅对已通过本机绝对路径检查的长目录使用扩展路径，保留逐级身份、重解析点和文件句柄复核。恢复测试用已验收的两个版本重建第一次改名后的布局，要求回执、名称、版本和程序摘要均与正常迁移一致。名称写入与版本写入之间的中断同样使用待办记录恢复，避免重复交换。

本地验证包括 workspace `cargo test --locked --offline`、strict Clippy、前端回归、Windows x64 隔离安装以及 Linux x64 helper 包校验。GitHub runner 上的完整工作流待验收。

## Alternatives considered

按文件名跳过安装器专有程序可以消除 ZIP 比对差异，却允许任意内容随同名文件进入备份。固定单一版本的文件集和摘要会增加历史版本维护成本，但能拒绝文件增删、内容变化和未知构建。把测试放在更短的目录能绕开路径错误，无法覆盖用户安装目录改名后的真实故障。

独立的安装事务测试可以复现崩溃恢复，但无法发现窗口关闭后进程继续运行。按窗口标题查找容易受界面语言和同名进程影响，因此通过本次启动的进程对象查找主窗并请求正常关闭。系统监听表查询必须成功，避免把权限错误误当作没有监听。

直接把现有 `package` job 的 Windows 分支改成 Rust ZIP，会立即移除正式 NSIS、签名和旧 update manifest 输入，破坏历史升级验收，因此暂不采用。继续只保留手动 `windows-rust-preview.yml` 无法让正式桌面 workflow 记录 Rust 验证结果，因此增加同一 workflow 内的独立验证 job。把 helper 交给 Windows runner 自行交叉构建会混入目标平台工具链与路径差异，继续由 Ubuntu x64 job 生成并通过 artifact 传递。

## Consequences

Windows Rust 构建现在随正式桌面 workflow 获得独立、无 Python 的持续验证和可下载 artifact。代价是普通 Windows 构建会额外执行一次 Rust workspace 与前端测试，并暂时同时产出旧正式包与 Rust 验证包。正式 release 切换仍需要完成 Rust installer、更新 manifest、签名、artifact 消费者和历史升级验收。
