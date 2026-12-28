# macOS Rust/Tauri 客户端候选

`bridge-desktop` 是 Rust/Tauri 本机命令宿主，不启动 Bridge Gateway、不监听 HTTP，也不创建 Bridge 管理命名管道或 Unix 套接字。退出桌面程序即结束整个进程；需要手机或 Web 服务时使用 Linux `bridge-cli`。

## 构建

原版桌面更新页按本机架构匹配 Rust ZIP，支持手动选择和校验下载。正式签名、安装替换与回滚仍待 macOS 原生验收。详见[桌面更新](desktop-updates.md#rusttauri-桌面)。

在 macOS 原生文件系统中运行（`build:mac` 默认指向 Rust；旧 Electron/Python 入口显式命名为 `build:mac:legacy`）：

```sh
npm run build:mac:rust
```

脚本通过 Cargo 构建 `bridge-desktop`，读取 `package.json` 的产品版本和 app identifier，组装未签名的 `Codex Mobile Bridge.app`，输出到 `dist/rust-macos/bridge-desktop-macos-<arch>.zip` 及 SHA-256 sidecar。运行时不需要 Python、Electron 或 PyInstaller。

该 ZIP 只是候选包：尚未接入正式签名、DMG、安装器、更新 manifest、历史升级回滚或真实 macOS UI/会话验收。不要把它上传为正式 release，也不要让旧 Electron updater 安装它。正式桌面 workflow 的 `rust-macos` job 只负责无 Python 的编译、测试、原版前端回归和候选 artifact；旧 `package` job 仍保留现有发布契约。
macOS Rust jobs also emit `rust-update-candidate.json` with verified archive sidecars. It is explicitly unsigned candidate metadata and is not a release updater manifest.
