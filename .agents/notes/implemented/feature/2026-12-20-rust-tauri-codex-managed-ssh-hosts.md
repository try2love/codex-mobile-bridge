# Agent Note: Tauri 受管 SSH HostId 只读接入

Status: implemented

## 问题

Codex 将受管 SSH 连接登记保存在[当前全局 SQLite 设置](../architecture/2026-12-17-rust-managed-ssh-host-registry.md)中。Windows Tauri 需要安全的观察入口，直接从页面提交 alias、路径或凭据会越过登记边界。

## 决定

- 增加只读 `codexRemoteHosts(null)` 命令，复用 Rust `Codex::remote_hosts`，只读取当前受信 Codex home 的 HostId、alias 和 displayName 投影。
- 请求只接受 `null`，最多返回 64 台已登记主机；页面不能提交 cwd、数据库路径、SSH 命令、密码或私钥。
- 概览诊断卡片按用户点击读取并展示；页面通过 HostId 按需读取远端会话、历史页和被动 observe，不接收 alias、cwd、任意命令或凭据。读取更多按钮立即禁用，in-flight 请求按 data 快照、HostId 与 offset 去重；不重复追加同一页，也不让旧快照阻挡新快照请求。请求只连接当前 helper 版本/摘要，不启动 Gateway、HTTP listener、命名管道或 Unix socket，也不 Resume 远端会话。
- Linux x64 helper 只从 Windows package 指定资源目录装载；首次部署或版本升级由 UI 显示目标 alias/HostId、SemVer、完整 SHA-256 和私有缓存路径并要求用户确认。原生确认绑定 canonical Codex home、完整 HostId/alias/displayName 快照及 helper 版本/摘要；确认后重新解析并比较，任何变化、过期或重复消费均失败关闭。确认文案转义控制字符与 bidi/格式字符，不接受 renderer 的 `confirmed` boolean；仅在核验一致后通过 SSH stdin 部署并以 Hello 核验。同版本/摘要复用，不覆盖冲突缓存、不使用 sudo。
- 资源副本与 Tauri adapter 保持同步，桌面 UI 只渲染受 Rust 校验后的文本字段。

## 验证

- WSL Debian ext4 `cargo test --offline --locked -p bridge-desktop -p bridge-transport -p bridge-cli`：Desktop 58 项、transport 26 项、CLI 控制台 5 项与 PTY 生命周期 4 项通过；远端测试覆盖确认快照变化、并发提示不覆写、一次性消费、bidi 转义和真实换行。
- `node --test tests/rust-tauri-codex-remote-hosts-ui.test.cjs` 5 项通过，覆盖 HostId-only 读取、确认提示边界、同 offset 分页防重、数据快照隔离和生成资源同步。
- Windows 预览包与隔离安装/崩溃恢复/回滚测试通过；安装后 Tauri 进程无 TCP listener。

## 后果与边界

该切片现在提供受管 SSH 列表、历史分页与被动 observe；不创建或 Resume 远端会话，不提供发送、停止、审批或实时事件。Helper 缺失时 UI 显示明确部署入口；真实 SSH 部署/读取尚未在本机完成，因为授权主机缺少当前摘要版本且远端首次写入必须由用户在 UI 确认。CC Switch/Magpie 真实远端兼容仍待该确认后的只读验收。

## 备选方案

- 继续调用旧 Python SSH 路由：拒绝，会重新引入 Python 运行时。
- 接受浏览器提交 alias/cwd 并直接执行 SSH：拒绝，无法证明目标身份和路径边界。
