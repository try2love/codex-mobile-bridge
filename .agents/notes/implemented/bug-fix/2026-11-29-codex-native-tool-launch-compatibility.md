# Agent Note: Codex 共享启动保留原生工具与持久解除接管

Status: implemented

后续[保持原生启动链的旁路接入提案](../../proposed/architecture/2026-11-29-codex-unmodified-native-attachment.md)调查更严格的 App/CLI/WSL 全功能保留目标。本篇是已知启动兼容问题的局部修复记录，不能作为全部原生功能无影响的证明；该轮调查未新增生产接入修改。

## 问题

Issue #280 的 macOS 日志包含 `dynamic_app_tools_peer_rejected reason=missing-code-signing-identity`。官方 App 的原生授权模块先检查连接者属于 App 的后代，再分别核验连接者、父进程和祖父进程的签名。原链路在官方 CLI 与 App helper 之间加入 Bridge gateway，使工具 Node 的祖父进程不再具有受信任的 OpenAI 身份。

Issue #284 的 Windows Computer Use 继承 `CODEX_CLI_PATH` 后以辅助调用方启动 `app-server`。普通启动分派器先从辅助进程的目录找内置 CLI，尚未进入透传分支便失败。显式启动还曾把 gateway 本身暴露为 CLI；原生工具保存该路径但没有私有分派变量时进入 gateway 参数解析器。停止网关并不会撤销用户环境或登录项，自动准备也可能重新安装覆盖。

## 决策

macOS 使用当前选中 App 随附、未修改且通过 OpenAI Team ID 与 `node` 标识核验的 Node 监督原生 CLI。App 继续持有 gateway 的 stdin 和生命周期，gateway 继续处理原有 JSONL 路由；监督进程把原生 stdin/stdout/stderr 文件描述符直接传给 CLI，不解析或缓存消息。原生工具看到的最近三级进程为官方 Node、官方 CLI、官方 Node。缺少或无法核验该 Node 时明确失败，不降级到原来会破坏工具的启动链。

运行记录单独绑定监督进程与原生 CLI 的真实 PID、镜像、父子边和代次。原 CLI 的 shell exec 仍只允许原有的进程身份过渡。每次控制操作重新核验全部进程，Bridge follower 退出不关闭 App 的原生 stdin；App EOF 或原生退出结束监督进程。没有修改官方二进制、授权模块、账号、provider、cwd 或端点权限。

Windows 普通与显式 App 启动统一暴露不可变分派器。只有核验过的选中 App 和默认配置进入共享 writer；其他调用者使用真实 CLI，并保留原参数及标准流。外部下载 CLI 继续使用已有原生缓存选择规则。遗留的 gateway CLI 路径只在明确的继承环境和 `app-server` 调用中透传到私有记录中的真实 CLI，不建立共享 writer。辅助执行子环境把 `CODEX_CLI_PATH` 改回真实 CLI，避免工具再次继承 gateway 路径。

共享账号面板提供“解除桌面 App 接管”。同一初始化锁下先持久保存 `enabled=false`，再停用普通分派配置，并只在当前环境仍等于本次安装值时恢复已记录的原值；Windows 保留原 registry 类型及未展开文本。macOS 只删除仍归本接入所有且内容未变化的登录 plist。其他工具的新环境或登录配置保持不变。旧版本没有原值记录时，只清除能核验归本接入所有的覆盖，无法重建未知历史值。

解除操作不退出当前 App 或终止原任务；自动准备、显式启动环境和新控制连接读取持久停用状态，不自行重新登记。完全退出并重开 Codex 后恢复原生启动。用户明确选择重新初始化后，仍走现有任务检查、正常退出与原生握手事务，再重新启用接管。

## 验证

- Windows 的两个生产入口回归先复现 `bundled_cli` 的同一异常，修复后验证辅助进程、下载缓存、透传环境和零 writer；另覆盖显式 dispatcher 与遗留 gateway 入口。
- 隔离签名夹具调用安装 App 的原生 `authorizeSocketPeer(false)`：未受信任祖先返回拒绝，使用生产监督实现返回 `authorized=true`。所有进程与 socket 均由夹具创建，不连接正在运行的 App。
- 监督进程回归验证二进制字节透传、真实 PID、原生 EOF、签名失败前置、进程代次与父子边。解除回归验证原环境恢复、第三方变化保留、并发变化不覆盖、登录项归属、自动准备停用和显式重新启用。
- 新 Swift 分派器编译成功；独立辅助调用方在停用配置下仍收到原始 initialize 字节，子环境使用原生 CLI。没有更改真实 GUI 会话环境或用户登录项。
- 196 项定向 Python 回归、164 项账号与客户端 Node 回归、模块边界和笔记格式检查通过。笔记链接全树检查仍报告已有的 `2026-11-12-chat-media-playback.md` 示例链接“本机路径”，本次新笔记链接均可解析。
- 安装包内真实 CLI 的 4 MiB loopback smoke 通过历史、发送、重连、编辑、中断与审批取消，配置文件字节不变。夹具明确使用合成 Python App 父进程和已核验的官方 Node，不把它当作真实 GUI 或手机验收。中断前按当前原生 `turn/started` ID 等待 Bridge 同步，避免把上一轮的短暂 `inProgress` 当作本轮就绪。
- Windows 原生 smoke 增加辅助 initialize、遗留 gateway 透传与解除后的分派器验证；本轮主机为 macOS，C# 编译及 Windows Computer Use 成品验收仍未执行。

## 备选方案

重签 Bridge 看似改动少，但无法获得官方 OpenAI Team ID，且会改变用户应用身份。关闭原生签名或祖先检查会削弱原生工具边界，不能作为兼容修复。停用共享连接可以恢复工具，但无法同时保留双端能力，因此仅作为用户可选择的恢复操作。改写官方 App 或插件配置会引入更新、签名和用户数据迁移问题，不采用。

## 影响

同一 App 拥有的原生运行时继续服务桌面和 Bridge，并保留原生工具的签名约束。macOS 增加一个监督进程及其身份回执；要求安装包保留可核验的原生 Node。Windows 辅助调用不再被错误地当作桌面 App，但实际 Computer Use 和安装器仍需在 Windows 验证。停用状态独立于网关实例持久保存，更新或自动启动不会覆盖用户的解除选择。

## 历史笔记核对

- [普通 GUI 启动](../feature/2026-11-22-codex-ordinary-launch.md)：部分取代接入停用后继续保留启动覆盖的行为，保留不可变分派器、第三方覆盖和正常初始化的约束。
- [Windows/Linux 普通启动](../feature/2026-11-22-codex-windows-linux-ordinary-launch.md)：保留安装身份与默认配置边界，补充辅助调用透传；Linux 菜单机制不在本次解除操作范围内。
- [宿主进程接入](2026-11-21-hosted-codex-desktop.md)：保留同一 stdin、状态与审批路由，macOS 在 adapter 与原生进程之间增加可核验的监督身份。
- [共享运行时提案](../../proposed/architecture/2026-11-08-codex-shared-desktop-runtime.md)：仍有独立的未完成目标，不因本次兼容修复删除或归档。
