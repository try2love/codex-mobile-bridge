# Agent Note: Linux Rust 远端助手隔离 Hello 烟测

Status: implemented

## Problem

`bridge-remote` 已有合成 stdio 协议测试，但交叉环境构建和本机 fake helper 不能证明 Linux x64 目标能够启动真实 Rust binary 并交换版本化帧。首次 SSH 部署、Codex 读取和远端会话不属于这项冒烟测试。

## Decision

仅把本轮 release `bridge-remote` binary 临时复制到用户明确允许的 `10.17.24.100` 测试主机随机私有 `/tmp/cmb-bridge-remote-smoke.*` 目录；目录权限为 0700。远端执行时用隔离环境，`PATH` 为空，`HOME`/`CODEX_HOME` 指向不存在的合成路径，只输入一个固定 UUID 的协议版本 1 `hello` 请求。比较远端与本机 SHA-256，并解码应答核对 frame length、协议版本、request ID、Linux x86_64 与 helper 版本。测试结束时逐文件删除该临时 helper 并移除空目录。

不扫描或读取测试主机 Codex 配置、历史、会话、密钥或进程；不安装到用户缓存、不改权限策略、不创建服务或开放端口，也不执行 list/history 请求。

## 当场审计

- [整体 Rust/Tauri 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)仍要求首次远端部署/升级显式确认、验证发布来源与摘要、用户隔离缓存及三平台验证。本烟测只验证已有可执行文件的 stdio `hello`。
- [Linux WSL Cargo 工作流](2026-12-16-wsl-cargo-linux-storage.md)将依赖、源码副本与产物置于 Debian ext4；本地 helper 从该缓存构建后才临时上传。
- [Rust Windows 预览安装](2026-12-16-windows-rust-preview-installation.md)是独立的桌面入口替换流程，不因远端 hello 成功而变更。

## Alternatives considered

只运行本地 fake subprocess 会少一次目标操作系统运行证据；永久安装 helper 或访问测试机 Codex home 会超出 hello 协议范围并引入远端数据风险。故选择一次性传输已校验摘要的 binary、仅发 hello 帧、并立即清理。

## Testing

2026-12-17 在 Debian WSL x64 使用 `bash scripts/cargo-linux.sh build --locked --release -p bridge-remote` 构建最新 binary，SHA-256 `a1a93d7e161b686a22d12d4d58022a304ac216e932e059ba31cacc0062439c4c`。通过已授权的 10.17.24.100 Linux x86_64 测试机上传到随机 0700 临时目录，远端 SHA-256 匹配；使用空 `PATH`、不存在的 HOME/CODEX_HOME，stdin 仅发送版本 1 `hello` frame。响应保留 request ID `00000000-0000-4000-8000-000000000001`，返回 `{kind:"hello", result:{os:"linux", arch:"x86_64", version:"0.1.0"}}`。仅删除本次创建的 binary、response 与空临时目录。未测试 SSH 首次部署、升级/拒绝流程、目标用户 Codex 目录、真实会话读取或持续传输。

## Consequences

确认此 Linux x64 binary 可在目标测试机以空 `PATH` 启动并执行最小控制帧；不证明 macOS、ARM64、远端用户数据或完整 Codex 操作可用。SSH/WSL 的部署授权、target identity 与发布验证仍需另行实现和验收。
