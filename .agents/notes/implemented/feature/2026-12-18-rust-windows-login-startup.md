# Agent Note: Rust Windows 登录自启动

Status: implemented

## Problem

Rust 平台层已有受限的 Windows 当前用户 Run 注册项适配器，但早期 Tauri 命令宿主仍固定返回 `loginStartup.supported=false`，且 Windows 打包脚本没有选择安装包构建 feature，导致正式安装用户看不到该入口。Tauri 已不托管 Gateway，因此恢复登录启动只能启动桌面控制台，不能复用旧版 `autoStart` 语义去启动服务。

## Decision

Windows 打包脚本使用 `installed-windows-package` Cargo feature；运行时还要求 EXE 名为 `Codex Mobile Bridge.exe` 且同目录含普通文件 `LICENSE`、`NOTICE` 和 `README.md`，开发构建、残缺包与非 Windows 平台保持 unsupported。`bridge-platform` 通过 HKCU `Software\\Microsoft\\Windows\\CurrentVersion\\Run` 管理名为 `Codex Mobile Bridge` 的固定用户值，不触碰 HKLM 或其他启动项。启用时写入当前桌面可执行文件的绝对路径和 `--login-startup` 参数，并回读核验路径及参数；关闭时只在现有命令与当前 EXE、参数精确匹配时删除该产品值，避免误删同名的其他目标。Tauri 登录启动不依赖 Gateway、远端助手或本机管理 IPC。

保存时先验证登录启动设置是否受当前完整安装包支持，再保存本机 profile，并应用注册表值；若 Run 项写入/回读失败，profile 可能已保存，用户可重试开关。profile 中遗留的 `autoStart` 不会使桌面宿主启动 Gateway。完整包以 `--login-startup` 启动时保持主窗口隐藏，正常启动仍显示窗口，托盘菜单可恢复控制台；关闭主窗口或选择托盘退出会结束整个 Tauri 进程。当前 Tauri 不运行 Gateway；离开交互界面后继续提供服务仅由 Linux `bridge-cli` 承担，见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Existing decisions

- [当前 Tauri 桌面命令宿主](../../implemented/architecture/2026-12-20-rust-desktop-command-host.md)：登录启动只管理 Tauri 控制台入口；隐藏启动可由托盘恢复，不启动或接管 Gateway。
- [迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：本次只补 Windows 桌面启动设置，不改变 Python 退役、Linux CLI 或其他平台的迁移范围。

## Alternatives considered

继续将该设置隐藏可减少预览功能面，但会继续丢失原 Windows 用户级行为，故不采用。引入跨平台自动启动插件可统一多系统实现，但当前只恢复 Windows 安装包已有的 user-scope 契约，而且必须保留对启动参数、包路径和固定注册表项的精确控制；本次采用 `bridge-platform` 中的 Windows 注册表适配器，不扩大 Linux/macOS 支持范围。

## Verification

- `cargo test --locked -p bridge-platform login_startup` 使用内存 Run 项适配器覆盖绝对路径引号、启停回读、不覆盖其他用户项、保留指向其他程序的同名值及错误路径/参数拒绝。
- `cargo test --locked -p bridge-desktop login_startup` 覆盖完整安装 payload 检测、登录参数隐藏窗口及保存 DTO 的布尔/移除约束；默认 Cargo feature 下开发/测试快照保持 unsupported。
- `cargo test --locked -p bridge-platform login_startup` 使用内存 Run 项测试当前用户注册值、启停回读与其他目标隔离。Windows x64 release 预览以 `installed-windows-package` 构建并打包，再通过隔离安装器测试验证 manifest、安装与回滚；测试不会读写实际 HKCU 注册表。
- `node --test tests/desktop.test.cjs` 验证 Tauri 登录启动文案明确是启动桌面控制台，而非 Gateway。
- 当前完整验证：`cargo test --locked --workspace` 为 `379` 项通过、`2` 项忽略；`cargo clippy --locked -p bridge-platform -p bridge-desktop --all-targets -- -D warnings -A dead_code` 与 `node scripts/check-rust-boundaries.cjs` 通过；`npm run test:desktop` 为 `2506` 项通过、`9` 项跳过。Windows 安装包由 `scripts/package-rust-windows.ps1` 以 `installed-windows-package` 构建，隔离安装/恢复/回滚测试通过；安装后用新 EXE 分别实测普通启动显示窗口和 `--login-startup` 隐藏窗口，两个状态均无 TCP listener。没有改变真实 HKCU 登录启动项，实际用户登录后自动启动仍待验收。
- 自动化测试未读写实际 HKCU Run 项；真实安装包登录与用户项设置尚未验收。

## Consequences

用户可在完整 Windows 包中管理自己的登录启动项，不需要管理员权限；开发构建和其他平台不会公开该设置，登录启动不会启动 Gateway，真实关闭窗口仍退出整个桌面程序。代价是注册表值与 profile 保存不是单一事务：若 profile 保存成功而 Run 值写入失败，配置已落盘但控制台会返回启动项失败，用户可重试。实现不迁移其他旧资料、不重写旧 Electron 项，也不在自动化测试里触碰真实注册表；实际用户登录后的系统启动行为仍待现场验收。
