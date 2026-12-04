# Agent Note: Linux 与多进程 Antigravity Desktop 平台边界修复

Status: implemented

## 问题

1. `_extract_run_installation` 在检测 extract-and-run AppImage 运行时，未核验进程 `env['APPIMAGE']` 解析后的文件身份是否等于目标 AppImage，且只匹配 `(deleted)` 路径而不匹配非删除实时解压路径。
2. Linux 凭据读取硬依赖 `python3-secretstorage`；当系统仅安装 `gi.repository.Secret`（GNOME Keyring）时导入与账号切换直接失败。
3. `login_processes` 与 `antigravity_lifecycle` 在多进程 Electron / Linux AppImage 下将 Chromium Helper、`ELECTRON_RUN_AS_NODE=1` Sidecar 及 `AppRun` 注入参数误判为外部非受控进程，导致单实例无法完成有界切换重启。
4. Linux `/bin/bash`（`huponexit=off`）下 `TerminalSession.stop()` 遗漏同会话作业控制子进程组，且 `current_cwd()` 缺少 `input_lock` 保护；Linux 桌面发现未对 `parts[0]` 取 basename 过滤；`desktop.py` / `codex_launch.py` / `interfaces.py` 存在异常或编码边界缺口。

## 决策

- `_extract_run_installation` 严格要求运行进程的 `env['APPIMAGE']` 解析后 `file_identity` 与目标 AppImage 一致，并兼容实时存在的 extract-and-run 路径。
- `bridge/platforms/linux/credential_vault.py` 保持 `secretstorage` 优先，缺失时降级至 `gi.repository.Secret`（v1）：锁定 `login` 集合（缺失才退回默认）、遇锁 Fail-Closed、拒绝多项匹配，且严格不反向导入 `bridge.clients` / `bridge.features`。
- `antigravity.py` 与 `antigravity_lifecycle.py` 在已校验主进程树内识别 Chromium Helper、不可 ptrace 的 sandbox helper、`ELECTRON_RUN_AS_NODE=1` Sidecar、AppImage `AppRun` 参数及安全 Wayland 标志，重启仅保留已验证活进程树环境；不引入 `SIGKILL`、按名强杀或删除 `Singleton*`。
- `posix/terminal.py` 在子进程启动时重置 `SIGHUP` 默认处置并在 `stop()` 清理同会话进程组（Linux `/proc/<pid>/stat`），对 `current_cwd()` 加 `input_lock`（保持仅用标准库以兼容 SSH 注入）；`linux/discovery.py` 按 basename 拦截 `env`/`sh`/`bash`/`dash`。
- 保留 `agy.version.json` SHA-512 校验，不放宽未签名二进制发现。

## 验证

在独立 PR 分支执行 `scripts/check-boundaries.py` 与平台／PTY／Antigravity 发现及账号切换定向单测，另通过只读实机探针验证运行中 Linux AppImage 的只读 `login_processes -> prepare -> bind_server -> verify` 流程；macOS / Windows 真机未在本机执行。

## 备选方案

本轮集成保留本 PR 的主体方案，没有重新选择平台或接入路线；缓存、Hook 和队列恢复的实际备选与取舍见[集成回归修正](2026-12-04-pr292-299-integration-regressions.md)。

## 影响

本地集成沿用原平台实现，未扩大退出权限或修改真实平台配置；macOS 上的平台模拟不能代替 Windows/Linux 实机验证。 后续修正与验证范围见[集成回归修正](2026-12-04-pr292-299-integration-regressions.md)。
