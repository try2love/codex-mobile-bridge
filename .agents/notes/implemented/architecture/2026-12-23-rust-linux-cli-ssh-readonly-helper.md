# Agent Note: Linux CLI 的受管 SSH 助手与只读网关

Status: implemented

## Problem

手机和网页只能通过 Linux CLI 网关读取受管 SSH 主机。网关需要同版本助手，首次使用或升级涉及写入远端用户目录。将这一步交给网页或被动读取，会让一次刷新触发远端文件变更。服务又能脱离终端运行，稍后打开的控制台可能来自另一份包。

## Decision

Linux x64 与 ARM64 的 `bridge-cli` 各自携带同次构建、同架构的 `bridge-remote` 和清单。服务进程从自身目录核对文件身份、版本、平台、架构、大小和 SHA-256，将 `SshRemoteLibraryFactory` 传给 `RunningGateway`。网关通过应用层接口取得摘要与只读能力。资源无效时仅关闭远端访问。

当前助手只接受协议修订 16。[已保存文件审阅](../feature/2026-12-29-rust-codex-recorded-file-review.md)使用签名历史游标和文件序号读取补丁，不接受工作区路径，不取得远端写权限。旧助手仍须经过原有显式确认流程升级。

按 H 请求当前实例的受管主机。控制台与后台沿用[设备管理的私有请求与回执](../feature/2026-12-25-rust-cli-device-access.md)。请求仅带包内助手摘要。后台先核对实例、本机 Codex 开关和摘要，再读取至多 64 个唯一 HostId 的登记。网页和手机只可使用原有读取路由。安装只能由交互控制台执行。

按 Enter 查看主机、别名、HostId、平台、架构、版本、缓存位置和完整摘要。控制字符与方向标记转义。只有终端完整显示确认内容后，十分钟内的 Y 才可消费这次确认。N 或 Esc 取消。执行前重新读取包与当前服务登记，核对同一实例、完整主机记录和助手身份。部署只占用一个前台任务，输入重复、服务更换和退出均不能触发重放。

[共享传输层](2026-12-17-rust-ssh-helper-versioned-invocation.md)只使用严格 OpenSSH 参数，按版本及摘要缓存。安装脚本读到标准输入结束才核验文件，客户端发送完成后先释放写端，再等安装结果。安装和复用都须通过同一目标的 Hello 握手。未知结果由用户核对。

独立的 [SSH 交互终端](../feature/2026-12-29-rust-ssh-workbench-terminal.md)由已登录的本机管理入口和 CSRF 显式授权，使用独立终端通道。历史模式仍拒绝终端帧；安装确认、网页不能指定别名和路径、未知写入不重放的约束保持有效。

## Claude 保存历史

已认证的原版工作台预取列表只读本机和当前 Codex 主机登记。选中 Claude 后最多四路按 HostId 请求，单个请求限时十秒。离线主机通过[共享退避](../bug-fix/2026-10-30-ssh-offline-isolation-and-backoff.md)隔离，应用层的历史不可用不记为 SSH 连接失败。刷新、切换客户端或退出登录会使迟到结果失效。持久列表快照只保存本机行。

详情与同步按[完整会话 ID](../feature/2026-12-19-rust-claude-readonly-history.md)查找目标，读取前后复核登记和启用状态，响应前复核登录。页面只在当前聊天可见时沿用原有按需轮询。网关本机的通知检查点、文件根及会话订阅均以本机来源为限。SSH 不提供这些能力。

## Alternatives considered

- 继续传入 None 会保持远端路由关闭，但使 Linux 唯一服务入口无法使用已实现的 HostId 只读 API，因此接入同构 factory。
- 运行时下载便于补齐不同架构，但缺少独立的来源证明和发布选择机制。随包助手把可执行文件绑定到已核对的本地包。
- 让 bridge-gateway 直接依赖 bridge-transport 会倒置适配器边界；保留 composition root 在 bridge-cli。
- 后台代为部署能减少前台等待，但会把远端写权限引入脱离终端的进程。前台异步执行可以继续响应退出和网关更换。

## Consequences

用户可从控制台部署或升级助手，再从已登录的原版工作台读取远端历史。前后台版本错开时需要先处理服务切换。不同摘要会占用独立的缓存空间。目标主机须具备同架构运行环境、可信主机密钥和非交互登录条件。包来源签名、真实 SSH 链路与 ARM64 实机仍需验证。

## Testing

- `cargo test --locked -p bridge-cli --test interactive_setup` 在伪终端覆盖取消、主机被替换、包被篡改、重复 Y、安装成功但握手失败的处理。
- `node scripts/smoke-rust-web.cjs --packaged --ssh` 使用解压后的 CLI，通过本地替身执行真实安装脚本和助手。核验首次安装的权限与摘要、复用时文件身份、两次握手、已登录的只读列表与历史、本机同 ID 隔离和撤销登记后的拒绝。随后验证离开、接管与确认停服。两套 Linux 打包作业都运行此检查。当前 SSH 测试还携带有效登录和 CSRF 提交创建，核对拒绝发生在助手启动之前。`read_only_helper_cannot_enumerate_creation_projects_or_start_a_thread` 另验协议层拒绝项目枚举及创建。
- Linux x64 解包验收使用本地 SSH 传输替身和真实 v9 助手。Chromium 从原版 Claude 列表打开 SSH 聊天并读到后续新增消息。接口检查覆盖同 UUID 本机隔离、向前翻页、同步、撤销登记、通知与工作区拒绝。Chromium 与 WebKit 的 1280 和 390 宽度另验本机会话更新、传输策略与网关生命周期。
- Debian x64 在上述测试外运行 `--packaged`，用 Chromium 和 WebKit 验证宽屏的目标会话 WebSocket 失效帧和窄屏 SSE。验收脚本从浏览器子进程环境移除 HTTP、HTTPS 和 ALL_PROXY 的大小写变量。WSL 中继承代理时 WebKit 两次在宽屏回退到 SSE，导致 WebSocket 断言失败。代理隔离仅作用于本机联调的浏览器。
- 本机模拟只替换 SSH 网络跳转，真实主机密钥、网络和跨主机文件系统待验收。

## Related

- [Linux CLI 服务生命周期](2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)
- [Tauri 受管 SSH 助手](2026-12-21-tauri-managed-ssh-helper.md)
- [Linux 用户说明](../../../../docs/linux-rust.md)
- [Rust 与 Tauri 迁移范围](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)
