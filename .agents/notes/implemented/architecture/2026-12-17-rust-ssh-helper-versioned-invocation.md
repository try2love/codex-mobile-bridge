# Agent Note: Rust SSH helper 版本化调用与启动核验

Status: implemented

## Problem

Rust helper 的 stdio 协议与 Linux x64 隔离烟测已经可用，但 transport 仍以摘要目录定位远端二进制，也没有校验启动程序实际报告的目标平台与版本。SSH 默认代理、转发与连接复用能力超出只读 helper 所需边界；版本升级还需要明确保留可回退的不可变缓存身份。

## Decision

`bridge-transport::Remote` 将 helper 的 SemVer 版本与 64 位 SHA-256 作为独立身份字段。版本只接受三段数字及可选的 ASCII prerelease，拒绝空白、前导零和 shell 控制字符；摘要只接受十六进制并规范为小写。远端程序固定从目标用户 `$HOME/.cache/codex-mobile-bridge/<version>-<digest>/bridge-remote` 启动，先要求目标为普通非符号链接文件，再逐次重算 SHA-256 后执行，并将该目录作为 `BRIDGE_HELPER_CACHE`。版本与摘要变化时使用不同目录，旧缓存不被覆盖。

每次调用固定启用 `BatchMode=yes`、`StrictHostKeyChecking=yes`、`UpdateHostKeys=no`，并关闭 agent forwarding、本地/远程端口转发、SSH connection multiplexing 与 local command；同时禁用 PTY 并设置连接超时。未知或变更的 host key 必须由 OpenSSH 拒绝，本实现不接受新密钥、不降级校验，也不复用任意网页提供的 SSH 目标。当前 stdio 协议为 [v13](2026-12-21-tauri-managed-ssh-helper.md)。`Hello` 必须返回清单所选平台、架构和预期助手版本。

HostId 到别名的解析由 `bridge-codex` 登记适配器负责。调用者必须从当前 Codex 目录重新解析唯一主机。安装只接受[桌面原生对话框](2026-12-21-tauri-managed-ssh-helper.md)或[Linux 前台控制台](2026-12-23-rust-linux-cli-ssh-readonly-helper.md)复核后的目标。`install_ssh_helper` 在启动 SSH 前核对助手的文件身份、大小和摘要。远端按用户核验目录所有者和权限。新版本在 `0700` 临时目录校验完成后无覆盖发布，同一版本目录必须完整匹配才可复用。

上传采用标准输入的文件结束信号划定边界。Tokio 1.54.2 在 Unix 子进程管道上的 `poll_shutdown` 可直接返回成功，保留 `ChildStdin` 会让远端 `cat` 继续等数据，客户端同时等 `INSTALLED`。传输层在写完后释放管道再读回执，随后核对进程退出和 `Hello`。超时或握手失败均由调用方提示核对结果。

## Existing decisions reviewed

- [受管 SSH 主机身份登记](2026-12-17-rust-managed-ssh-host-registry.md)：继续将不透明 HostId 作为登记键；当前 Tauri 不接收页面传入 alias，旧 Gateway allowlist 仅为历史路由契约。
- [受管 SSH HostId 只读路由](2026-12-17-rust-ssh-readonly-gateway.md)：记录旧 Gateway 的只读数据路径；当前 Tauri 的 HostId/session/history/observe 接线和部署确认见[Tauri SSH helper 读取架构](2026-12-21-tauri-managed-ssh-helper.md)。
- [Codex rollout 历史分页](2026-12-17-rust-codex-rollout-history-pages.md)：helper 的 HMAC 游标密钥仍驻留目标用户私有 helper 缓存；版本/摘要变化或删除缓存时，未完成游标失效。
- [SSH 离线隔离与退避](../bug-fix/2026-10-30-ssh-offline-isolation-and-backoff.md)：单主机失败不应阻塞本机或其他 HostId；这里仅强化单次连接的 host-key 和能力边界，不实现退避调度。
- [Linux Cargo ext4 工作区](../process/2026-12-16-wsl-cargo-linux-storage.md)：Linux 构建继续通过 WSL ext4 中的 Cargo source/target，不将高频构建 I/O 移到 Windows 挂载盘。
- [隔离 Linux helper 历史烟测](../process/2026-12-17-linux-remote-helper-history-smoke.md)：真实 Linux x64 helper 只使用合成 Codex HOME/CODEX_HOME 验证只读分页，未覆盖 SSH 部署或真实会话。

## Alternatives considered

仅用 SHA-256 作为缓存目录已经可提供内容寻址，且同一字节可以跨版本复用；本阶段仍选版本加摘要，以便运维明确识别协议兼容的发布版本并在不同发布身份间切换，代价是相同字节可能占用多个目录。保留 OpenSSH forwarding、agent 与 multiplexing 默认值可以减少连接参数，但只读 helper 不需要这些能力，因此选择逐项关闭。接受未知 host key 或遇错切换到 Python 可以提高首次连接成功率，却会削弱目标身份与无 Python 运行时约束，故不采用。

## Testing

Debian 的 `bridge-transport` 测试覆盖清单、严格 SSH 参数、协议、安装、复用、篡改、链接、权限和并发锁。`bridge-cli` 伪终端与 `smoke-rust-web.cjs --packaged --ssh` 通过前台入口验证实际管道释放、失败握手、打包助手和远端只读历史。仅以同步管道直接调用安装脚本的测试无法复现异步写端未释放的问题。

## Consequences

版本目录提供不可变缓存，旧包可以找到各自的助手。摘要用于校验内容，发布来源另由安装包分发链核验。真实 OpenSSH 主机的首次部署及跨版本升级待验收。
