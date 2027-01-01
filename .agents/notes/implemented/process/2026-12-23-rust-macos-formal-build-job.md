# Agent Note: 正式桌面工作流中的 Rust macOS 编译矩阵

Status: implemented

## Problem

独立 workspace 编译不能检出 macOS `.app` 资源布局、前端或发布归档的错误。

## Decision

新增 `rust-macos` 矩阵，在 macOS ARM64 与 Intel runner 上执行 Rust boundary check、格式、workspace Clippy、workspace 测试、原版桌面前端回归，并通过 `scripts/package-rust-macos.sh` 组装带 `Info.plist` 的未签名 `.app` ZIP 与 SHA-256 sidecar，上传独立的 `bridge-desktop-macos-<arch>-rust-build` artifact。该 job 不安装 Python、Electron 或 PyInstaller，也不把候选包当作签名 DMG 或正式更新包。

[Rust 运行链切换](2026-12-30-rust-runtime-cutover.md)采用两个 macOS 架构的 Rust ZIP，旧 DMG 与 Electron 构建已从正式工作流移除。

`desktop.yml`、`rust-client.yml` 与 `tests.yml` 的 macOS 检查使用规范短路径 `TMPDIR=/private/tmp`，避免默认 `/var` 链接触发目录身份拒绝。回执夹具显式建立 `0700` 缓存和状态目录，不依赖执行用户的 umask；公开权限反例要求拒绝后权限与内容不变，数据库链接反例要求确实到达文件类型检查。原生目录、owner 和文件边界不因测试环境改变。助手安装的 macOS 命令约束见[版本化调用](../architecture/2026-12-17-rust-ssh-helper-versioned-invocation.md)。

`scripts/smoke-rust-macos.sh` 用 `CFFIXED_USER_HOME` 隔离 Foundation 的主目录、资料与缓存。每轮只针对自己启动并核验过映像的应用进程。默认运行两次正常退出。辅助功能预检通过后另测主窗关闭按钮，允许事件投递时再测 ⌘W。夹具核对按钮所属 PID，发送快捷键前核对前台进程和焦点窗口并使用 `CGEvent.postToPid`。每轮等待进程实际退出，并在已设置网关自启的合成资料中检查 TCP 监听与日志。

## Verification

`bash -n scripts/package-rust-macos.sh`、`js-yaml` 解析 `.github/workflows/desktop.yml` 成功；`node --test tests/windows-packaging-entrypoint.test.cjs` 通过 6 项；`git diff --check` 通过。Hosted macOS runner 尚未执行，不能把本地 Windows 或 Linux 构建结果当作 macOS 原生验收。

2026-12-29 的独立 ARM64 Mac 使用锁定源码快照、工具链及离线依赖。规范临时根目录下首次全量仍有回执夹具 7 项、助手安装 2 项失败；全工作区 Clippy 的 `-D warnings` 通过。失败保留为独立批次，修正后的回归与候选组装另行记录，不用编译通过替代运行结果。

ARM64 Mac 的独立源码归档有 2,296 个文件，SHA-256 为 `c869bda6ff9eefea65080e649ae2d4b9971f029c59f2ac78096dfc338a9cd542`。全工作区 103 个顶层目标共 1,406 项通过、12 项忽略、0 项失败。其中桌面 149 项通过、3 项忽略，Gateway 208 项通过、4 项忽略。严格 Clippy 与 `cargo fmt --all -- --check` 通过。

受影响的 `bridge-remote`、`bridge-transport` 在 Windows 合计 47 项通过、2 项默认忽略；Debian ext4 副本的两个包为 67 项通过、1 项默认忽略，两端严格 Clippy 均通过。这些包级结果与 Mac 全量分别留证，不能相加描述成同一次三平台全量。

`bash scripts/package-rust-macos.sh` 组装 `2.2.4` ARM64 候选。ZIP 的 SHA-256 为 `c67167767a96e30dac1ef57b54a7b5926e8e45b10827ad71b3233251816109f7`，助手为 `f6ee3bc3a2c0919bb1a8932b546c765ee955e43ca034f80fd666c0d053fb3b2e`。核对归档摘要、13 个归档项及应用身份。独立的[原生登录夹具](../architecture/2026-12-22-rust-tauri-zcode-incognito-login-window.md)在同一份 Rust 源码下返回 `completion-and-forget-verified`，使用合成身份。

该 ZIP 解包后在已登录桌面运行。两轮正常退出、一次主窗关闭按钮、一次 ⌘W 均观察到可见主窗和零码退出，每轮 TCP 监听为零，资料目录未产生网关日志。移除 `CFFIXED_USER_HOME` 的反例在启动前命中隔离守卫。

Apple Design 资料中的 `the-menu-bar.md › App menu` 将 Quit 定义为退出应用，`windows.md › Windows` 区分系统窗口控件与主窗口内容。本入口只核验窗口存在与原生退出结果，沿用本项目已有的关闭即退出约定，不改变原版页面或把该结果扩大为布局、可访问性和完整菜单评审。

较早的 [Mac ZCode 登录权限修正](../architecture/2026-12-29-rust-macos-zcode-profile-vault.md)候选 `c5aaf026…` 另验两轮正常退出与空 `PATH` 下的助手 Hello。修订 16 成功，15 和 17 均拒绝。真实账号、Intel、签名、公证与正式升级仍待验收。

## Alternatives considered

立即把 macOS `package` job 改成 Rust 裸 binary 会移除现有 DMG/ZIP、签名和 updater 输入；只依赖独立 Rust workflow 又无法在正式桌面 workflow 留下同次源码的 macOS 结果，因此先增加隔离编译矩阵。

将整个测试进程的 umask 改成 `0077` 可以让回执夹具通过，却掩盖了测试前提并影响其他用例；夹具只对自己创建的路径设置权限。放宽生产目录检查可以接受默认临时目录，但会改变文件边界，因此使用规范测试根目录并保留公开权限和链接拒绝断言。

Mac 图形测试仅设置 `HOME` 更接近 Unix 夹具，但原生 Foundation 探针确认它仍指向真实用户的资料与缓存，故拒绝据此启动候选。按 bundle 名或进程名退出更短，却可能命中已有应用；夹具使用自己创建的精确子进程。把原生退出请求的成功返回当成程序退出能减少等待，但 SDK 明确说明该方法可能先于实际退出返回，因此必须另验进程状态和退出码。

## Consequences

macOS 平台作业在正式组装前核验 `.app` 与对应归档。签名、公证及真实设备上的运行仍各自需要平台证据。
构建入口和候选边界另见[macOS Rust/Tauri 候选说明](../../../../docs/macos-rust.md)。
本地 `build:mac` 和 `build:mac:rust` 调用同一原生构建。
