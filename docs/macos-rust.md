# macOS Rust/Tauri 客户端候选

`bridge-desktop` 是 Rust/Tauri 本机命令宿主，不启动 Bridge Gateway、不监听 HTTP，也不创建 Bridge 管理命名管道或 Unix 套接字。退出桌面程序即结束整个进程；需要手机或 Web 服务时使用 Linux `bridge-cli`。

## 构建

本机 Rust 回归与 CI 使用 `TMPDIR=/private/tmp`。macOS 默认临时目录常经过 `/var` 符号链接，严格的目录身份和不跟随链接检查会拒绝这类路径。使用规范的短临时根目录后，夹具仍逐次建立私有目录，并保留替换、链接和权限检查。该设置只作用于测试与构建环境。

原版桌面更新页按本机架构匹配 Rust ZIP，支持手动选择和校验下载。正式签名、安装替换与回滚仍待 macOS 原生验收。详见[桌面更新](desktop-updates.md#rusttauri-桌面)。

在 macOS 原生文件系统中运行以下命令。`npm run build:mac` 与 `npm run build:mac:rust` 调用同一脚本。

```sh
export TMPDIR=/private/tmp
npm run build:mac:rust
```

脚本通过 Cargo 构建 `bridge-desktop`，读取 `package.json` 的产品版本和 app identifier，组装未签名的 `Codex Mobile Bridge.app`，输出到 `dist/rust-macos/bridge-desktop-macos-<arch>.zip` 及 SHA-256 sidecar。运行时不需要 Python、Electron 或 PyInstaller。

`desktop.yml` 的 `rust-macos` 作业在 x64 和 ARM64 上编译、测试并组装原版界面的 Rust 应用，校验 ZIP 摘要与包内原生程序。每种架构独立交付候选 ZIP 与更新元数据，供 `rust-assembly` 核对。正式签名、安装替换和跨版本恢复各自需要原生验收。

ARM64 Mac 的工作区测试通过 1,406 项、忽略 12 项，严格 Clippy 和 `2.2.4` 候选 ZIP 校验通过。已登录桌面验证了两次正常退出、关闭按钮和 ⌘W，四轮均零码退出，主进程没有 TCP 监听或 Gateway 日志。Intel、正式签名和升级仍待验收。[Mac 原生构建记录](../.agents/notes/implemented/process/2026-12-23-rust-macos-formal-build-job.md)

## ZCode 官方登录

原版 ZCode 面板通过 Rust 本机命令登录、查看状态、预检连接和忘记登录。Mac 使用 Rust 资料目录内的 `.credential-vault/key` 和 CMB1 加密容器，登录密文保存到私有 SQLite。登录窗口只有一次性的完成权限，主页面只能看到脱敏状态。目录、文件、链接或密钥身份变化后，需重新核对。

ARM64 原生存储与桌面回归、容器互操作及合成 Relay 检查已通过。原生登录窗口另以合成回执验证捕获、受限 IPC、保存和忘记，并检出缺少 Mac 权限及资料隔离失效的反例。真实账号授权、完整人工交互和真实账号 Relay 尚未验收。开发者夹具入口见 [验证说明](../tests/README.md)，格式、权限和验证范围见 [Mac ZCode 资料容器](../.agents/notes/implemented/architecture/2026-12-29-rust-macos-zcode-profile-vault.md)。

## 窗口与正常退出验收

在有 Xcode 命令行工具、且当前用户已登录图形桌面的 Mac 上运行：

```sh
bash scripts/smoke-rust-macos.sh "/path/to/Codex Mobile Bridge.app"
```

脚本先核对 Foundation 的主目录、资料和缓存隔离，分别运行两轮普通退出。若用户已授权辅助功能，脚本会按本次子进程的 PID 操作主窗关闭按钮。事件投递预检通过时，还会核对窗口焦点并发送定向 ⌘W。结果中的 `closeButtonExercised` 与 `keyboardShortcutExercised` 记录实际执行情况。
`rust-update-candidate.json` 记录已核验的 ZIP 与摘要，供发行组装使用。应用内更新另行核验签名清单。
