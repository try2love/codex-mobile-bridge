# Agent Note: 正式桌面工作流中的 Rust Linux 验证矩阵

Status: implemented

## Problem

原桌面工作流仅产出 Electron 安装包。独立的 Linux CLI 与 Tauri 桌面需要在相同提交下分别核对服务生命周期、架构与包内助手。

## Decision

新增 `rust-linux` 矩阵，分别在 Ubuntu x64 与 ARM64 runner 上执行 Rust boundary check、格式检查、workspace Clippy、workspace 测试、原版桌面前端回归、`scripts/cargo-linux.sh package-linux desktop` 和 `package-linux cli`。两个包都用 sidecar SHA-256 校验；CLI 额外在无图形环境执行 `--version`，x64 桌面额外运行 `smoke-rust-linux.sh`，确认 Tauri 桌面不启动 Gateway listener。该 job 不安装 Python、Electron、PyInstaller，也不消费旧 Gateway。

[Rust 运行链切换](2026-12-30-rust-runtime-cutover.md)采用同一次运行的两个 Linux 架构制品。桌面和命令行归档各有独立摘要。

## Verification

`tests/fixtures/linux-packaging.sh` 按打包器使用的命令生成隔离的 VNT 测试文件。CLI 解包后逐项比较助手、两份许可证和源码归档，并重算助手摘要。Debian x64 上的四项入口测试通过，覆盖模拟 x64 与 ARM64 的目标选择、错误架构拒绝和归档内容。

Linux 与 macOS 桌面打包器共用 `scripts/package-rust-product.sh`，按根产品版本和标识覆盖 Tauri 配置。Windows 从同一个产品文件取值。三个打包器均在暂存时运行桌面 `--version`，要求实际 Tauri Context、构建期产品元数据与本次打包输入匹配。该路径在创建资料、窗口和网络服务之前返回。仅检查清单会放过旧程序与新清单混装。CLI 和远端助手使用独立版本。详见[产品身份](../../proposed/architecture/2026-12-22-rust-tauri-product-identity-profile-transition.md)。

Debian x64 的打包夹具覆盖两种架构和身份错配。2026-12-29 的真实 x64 桌面归档通过摘要和产品身份回读，并从该归档解包后，在隔离 Xvfb/D-Bus 中两次启动、关闭主窗口和等待零码退出。两次均无 Gateway listener 或日志。归档 SHA-256 为 `ea68516a5094913035fad3f1b3d759a3a1b3e949b57e534354c659e0c5418094`，取回 Windows 工作树后的摘要相同。Mac 原生包及正常退出证据另见 [Mac 验证](2026-12-23-rust-macos-formal-build-job.md)。

本地使用 `js-yaml` 解析 `.github/workflows/desktop.yml`；`node --test tests/windows-packaging-entrypoint.test.cjs` 的早期定向批次通过 4 项。WSL Debian 的 Linux ext4 build copy 生成并校验桌面与 CLI 归档，CLI `--version` 输出 `0.1.1`。当前桌面 smoke 使用项目已提取的图形 SDK、系统键盘数据和独立用户/挂载/PID 命名空间；其中临时 X11 目录与 xkbcomp 路径只在该命名空间内可见，系统仍未安装 xkbcomp。直接在宿主 X11 目录和错误 SDK 键盘数据路径运行的失败保留为环境前提结果。当前通过不代表 GitHub hosted runner 或 ARM64 真机已执行。

Claude 待确认通知的最终 CLI 候选归档 SHA-256 为 `763a27782f1d727ad481105449c0587bbac6777e927235b075d2f07448f77f10`，包内助手为 `984903da7a7ab5cac659821fbde0cd54e56b771df8479decedd0177e9eb17cf8`。Windows 取回副本与 Debian 归档摘要一致，11 项受影响源码及锁文件摘要相同，载荷没有 Python/Electron。该归档解包后以真实 Claude Code `2.1.358`、隔离模型服务和原版工作台完成 Chromium/WebKit 宽窄四视口回归，包括待确认收件箱、ntfy 去重、回答、发送、停止、登录交接、新建和附件输入；没有将源码夹具或此前候选结果代替该解包产物的运行结果。详见[通知运行链](../architecture/2026-12-24-rust-gateway-live-notification-runtime.md)。

包含[当前协议账号与建议归属](../architecture/2026-12-30-current-codex-account-runtime.md)的 CLI 归档摘要为 `9caabfd9160fbe8eade05a2f303a0113abdbde15f0447676d2b019a1b4ea7a56`，包内助手摘要为 `d8133f6b57d91187ee719934262ffc30d45f0bd29442eddedde2ee005e7a1948`。Windows 副本与 Debian 构建归档一致，13 项受影响源码与锁文件逐字节匹配，载荷没有 Python/Electron。该归档再次解包后，以 Linux 原生 Claude Code `2.1.358`、隔离模型服务和原版工作台完成 Chromium/WebKit 宽窄四视口；通知、审批、发送、停止、登录交接、新建和附件链均通过。首轮夹具从挂载目录选择的 Claude 启动器超时，失败日志保留，使用已核验的 Linux 原生 CLI 后全组通过，未改变产品代码或断言解决该环境问题。

Linux CLI 的[入口与自动封禁来源](../architecture/2026-12-24-rust-gateway-live-notification-runtime.md)候选归档摘要为 `ba8e433a93444c5c5ad9814af83e45ca78cafe63623c947b04b574bc76d7eb49`。Windows 取回副本与构建归档一致，9 项构建输入与 Linux 副本逐字节匹配，6 个载荷文件没有 Python/Electron。该包解包后的程序在临时资料和实际私网入口运行，验证入口与封禁各一次投递、旧登录撤销、无重复、无秘密账本和正常退出；同一包以 Claude Code `2.1.358` 及隔离模型服务完成 Chromium/WebKit 宽窄四视口原版工作台。原生监听专项另在 Windows 与 Debian 显式运行通过，默认忽略不计为已执行。首轮新夹具误读服务记录字段的失败日志保留，修正夹具后通过，未修改产品满足断言。

## Alternatives considered


直接把现有 `linux` job 改为 Rust 会立即移除 Electron/Python 正式包和尚未迁移的 Debian/AppImage/updater 合同；只继续依赖 `rust-client.yml` 则无法在正式桌面 workflow 中留下同次源码的 Linux 桌面证据，因此先增加隔离矩阵。

## Consequences

正式组装消费 Linux 原生归档。任一架构缺包、摘要或身份不符都会阻止整组候选进入发布阶段。
本地 `build:linux` 构建 Tauri 桌面，`build:cli:linux` 构建独立网关。两者在各自入口验证。
