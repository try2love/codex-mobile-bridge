# Agent Note: Tauri WSL 目标只读登记

Status: implemented

## 问题

WSL 目标登记文件已经由 Rust storage 管理，但 Tauri 桌面没有安全读取入口。直接把 `codexHome` 或发行版命令交给页面会重新引入任意路径、唤醒发行版和远程执行风险。

## 决定

- 增加 `wslTargets(null)` Tauri action，只从当前资料目录打开 `WslTargetRegistry`，筛选已登记且启用的目标。
- 响应只投影 `id`、`distribution`、`user`、`label` 和 `enabled=true`，不返回绝对 `codexHome`、凭据或命令。
- 请求只接受 `null`；对象、路径和写入字段全部拒绝。读取在有界 `spawn_blocking` 任务中完成，不调用 `wsl.exe`、不唤醒发行版、不启动 helper/Gateway/套接字。
- `bridgeDesktop` 暴露 `wslTargets`，当前只提供契约入口，后续 UI 可按需显示，不授予目标变更或会话控制能力。

## 验证

- `cargo test --locked -p bridge-desktop wsl_targets_are_read_only_enabled_safe_projection_and_never_execute` 通过。
- Rust 资源 adapter 与生成前端副本包含相同 `wslTargets` action；空参数和伪造 mutation 的拒绝由 Rust 单测覆盖。

## 后果与边界

该切片只读取已有登记，不扫描发行版、不注册目标、不执行远程 Codex、不提供 SSH/WSL session list、history、send 或 stop。真实 WSL 用户目录权限和跨平台行为仍需平台验收。

## 备选方案

- 从页面提交 distribution/user/codexHome：拒绝，无法证明目标身份且可能越界。
- 为了列出目标自动运行 WSL 探测或 helper：拒绝，读取登记不应唤醒发行版或引入服务生命周期。
