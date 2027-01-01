# Agent Note: 保持 Codex 原生启动链的旁路接入

Status: proposed

[Rust 网关迁移](2026-12-16-rust-tauri-gateway.md)同样受原生执行者核验约束，重构本身不证明本提案已实现。

## 问题

用户要求 Bridge 完整保留 Codex App、CLI、WSL 的原生功能及已有任务；连接进程与父、祖父进程的原生签名检查保持不变。修复已知工具异常，不等于所有原生功能没有受到影响。

[已实现的启动兼容修复](../../implemented/bug-fix/2026-11-29-codex-native-tool-launch-compatibility.md)解决特定辅助调用和签名拓扑，但继续安装 `CODEX_CLI_PATH`、加入 Bridge 路由及 macOS Node 监督进程。当前官方 App 的跨平台代码还用 CLI 覆盖参与 daemon、Windows app-contained core 与 WSL 可执行文件选择。因此它不能作为“不改变原生启动链”的接入证明。

本轮只做被动身份与端点核验、允许列表内的独立只读连接，以及自有配置和 loopback 模型上的隔离实验。没有修改生产接入代码、用户环境或原生配置，没有重启实际 App、CLI daemon、WSL，也没有对真实线程发送 resume/start/send/stop 或审批回复。

## 提案

接入优先级为：原 App 已发布且可核验的私有 IPC；原 App 已经使用的同一官方 daemon；能力不足时保留准确限制。不得为恢复控制能力自动改写启动环境、另起 daemon 或恢复同 ID 线程，并把它称为附着原 App。

只读探针在发送初始化前核验原生 endpoint、peer PID、UID 和进程代次。初始化是独立外部连接的握手，不能替换 App 既有连接。被动阶段只允许发现、loaded/list 和不包含正文的 thread/read；不订阅任务、不消费审批、不恢复线程。仅有相同 `CODEX_HOME`、保存历史、账号或线程 ID，不证明相同 writer。

### 原生连接与执行进程的交叉核验

Windows 和 Linux 控制端点由系统核对进程与代次。代理进程与端点探针各自建连。为确认本次握手实际进入的服务，在同一 JSON-RPC 连接读取当前协议的 `server/diagnostics`，将 `process.id` 与握手前后两次核实的端点 PID 比较。新建 App 聊天使用的短命 stdio 则与启动的子进程比较。只检查 home 和版本号无法区分同一目录的多个执行者。只有进程编号而没有父进程、原生会话与任务证据，也不能取得原 App 的控制权。

### 本机与远程观测

| 环境 | 原 App 与 writer 证据 | 原生端点结果 | 能够证明的范围 |
| --- | --- | --- | --- |
| macOS | App 14255 → host 14349 → 既有 Bridge adapter 14356 → 官方 CLI 14367 | 原 `ipc/ipc.sock` 文件仍在，但连接被拒绝；14367 没有可见命名 Unix 监听 | 当前原 App 使用既有 hosted stdio，未找到可用的无侵入原生控制入口 |
| Windows | App 37220 → host 32352 → 既有 Bridge adapter 46544 → 官方 CLI 47032 | 原生 `codex-ipc` 命名管道打开返回 error 2 | 当前未找到可用的原生 IPC；不能把现有 Bridge 管道当作官方旁路 |
| Linux | 原 App 522613 → 既有 adapter 522972 → 官方 CLI 522977 | `SO_PEERCRED` 确认私有 IPC 属于原 App；独立 initialize 成功，peer 代次和 inode 不变 | 只证明 broker 握手可用；原生 owner 能力尚未验证 |
| macOS 既有 daemon | 登记 PID 94875，官方 0.172 路径，父进程 1；与 App writer 14367 不同 | 核验 peer 后独立 initialize/loaded-list 成功，loaded=0；代次、端点不变，无审批请求 | 官方 CLI daemon 有外部只读通道；不证明 App 使用它 |
| Windows 既有 daemon | 登记 PID 39552，与 App writer 47032 不同 | 仅核验既有进程与 PID 回执，没有把它当作 App 通道发请求 | 同目录下存在 daemon，不等于同 writer |
| 已运行 WSL | 只进入原本运行的唯一发行版；既有 daemon 674，UID 1000，startTicks 5568，0.164 路径 | 核验 Unix peer 后独立 initialize/loaded-list 成功，loaded=0；代次、端点不变，无审批请求 | 原 WSL CLI daemon 可被动读取；不证明 Windows App 使用同一执行器 |

Linux 探针还曾把 App-server 的 `thread/loaded/list` 发给 Desktop IPC broker，得到 `no-client-found`。两者协议层不同，生产 Desktop 协议使用 `thread-owner-discovery` 等方法；该结果不能证明原 App 没有可用 owner。保留原始证据并标记为方法选择不匹配，不计为原生控制能力验证。

随后只读核对 Linux 安装包，确认 `early-bootstrap-631-323d6d878201a736.js` 约 914312 字符处实际注册 `thread-owner-discovery`，主协议表对应版本 1。没有再向实际 App 发请求；正确 owner 查询的运行时结果仍待验证。

### Windows SSH 远程桌面会话现场复核（2026-12-12）

用户报告远程主机的手机页面反复重连，并显示“桌面 App 未连接，请打开 Codex App”。本次是只读调查，未实现本提案，未重启网关、App 或远程 daemon，未执行 thread/resume、发送或审批。以下时间均为北京时间；私有脱敏证据位于 `.local/investigations/20261212-ssh-reconnect/evidence.json`。

已安装 Bridge 为 2.2.3，Windows Codex 为 26.1209.2770.0，远程原生 daemon 为 0.174.0。网关本地管理通道报告目标 SSH 主机 `online`、`failures=0`、无退避；远程 daemon 与两个已有 proxy 进程均在。当前 App 日志仅记录 19:46:21 开始连接和 19:46:25 初始化成功，至采样时未出现该主机后续断连或重试状态变化。所查聊天的原生元数据为 `originator=Codex Desktop`，数据库 `source=vscode` 不应将它误判成独立 VS Code 会话。

Windows 旧入口 `\\.\pipe\codex-ipc` 的系统核验返回 error 2；通过生产 `DesktopIPC.connect()` 连接同一入口，立即得到与截图完全相同的“桌面 App 未连接，请打开 Codex App”。当前 Bridge 专用管道存在，活动记录、进程代次与端点身份核验通过。一次独立源码客户端握手返回连接已关闭，因此只把该探针计为端点身份与监听证据，不宣称新的本地控制连接已验收。

源码中 `Bridge.for_host()` 将父实例当时的 `ipc.path` 固定给远程 Bridge；远程实例没有启用本机 `codex_home` 的 hosted 端点重新发现。`DesktopIPC` 的 hosted 路径仍将非 local 主机交给 legacy 连接；`_Follower.handle()` 明确只接受 local 主机。故本机适配器就绪不能证明 SSH 桌面会话可接入；将远程请求直接指向当前本机专用管道也不能补齐主机身份和原生 writer 能力。未读取网关内存，不能进一步断言运行中的远程实例缓存的是旧专用管道还是旧公开入口。

网关在 21:32:27–21:32:47、21:33:12–21:33:33 分别记录约 20.66 秒、20.23 秒的重连请求并返回 409；App 导航记录与该远程聊天的访问时间相符。`activate()` 在显式打开原聊天后最多等待 20 秒反复附着，解释了页面长期转圈再失败的时序。HTTP 日志本身没有主机与聊天字段，因此这些请求保留为时间相关证据，不声称逐请求身份已经完整追踪。21:22 另有云中继关闭记录，但旧 IPC 缺失可以在本机独立复现，不应将持续的会话控制失败都归因于手机网络。

本次确认的故障层是远程 Desktop 会话的 Bridge 控制接入，不能从页面文案反推 SSH 或远端 Codex 持续重启。仅能读取历史或完成 initialize 不足以验收；反复重试、延长等待、重启远端服务或改为独立 CLI 执行者都不能替代同进程、会话身份、事件与审批归属核验。此处保留只读调查证据；后续针对 Linux 已有 daemon 的实现、显式接续及验证边界见[SSH 桌面原生重连修复](../../implemented/bug-fix/2026-12-12-ssh-desktop-native-reconnect.md)，不代表本篇跨平台旁路接入提案整体完成。

本节补充现有提案的 Windows 与同一 daemon 接入证据，不改变方案决定。[本机连接恢复](../../implemented/bug-fix/2026-11-21-desktop-connection-recovery.md)与[显式 IPC 重建](../../implemented/bug-fix/2026-10-30-desktop-ipc-rebuild-and-send-receipts.md)部分重叠，继续保留本机恢复与未知写入不重放规则；[SSH 离线隔离](../../implemented/bug-fix/2026-10-30-ssh-offline-isolation-and-backoff.md)和[元数据读取重试](../../implemented/bug-fix/2026-11-16-passive-metadata-retry.md)处理不同故障，本次没有相应离线或维护线程退出证据，不替代这些决定。没有新增、删除或归档其他笔记。

### Windows 当前安装的被动复核（2026-12-29）

本机已安装 Codex App `26.1218.14179.0`。只读检查包内 `app.asar` 的端点构造及系统进程元数据：Windows 官方 Desktop 端点仍为 `\\.\pipe\codex-ipc`，本次命名管道清单中不存在该端点；当前 App 内的官方 CLI writer 仍由旧 `bridge-desktop-runtime` bundle 中的冻结 Gateway 启动。没有打开控制连接、读取聊天或凭据，没有重启 App、writer 或已有服务。

同一归档将所查的本地 daemon 分支限定为非 Windows 条件。因此另一个可核验的 CLI daemon、通过隔离账号测试的 Codex `0.180.0`，以及窗口退出原语，都不能替代当前 App 的同 writer 证明。Rust 账号事务现有的[退出记录与共享初始化锁保护](../../implemented/feature/2026-12-28-windows-codex-native-selection.md)仅阻止未确认退出期间写入，不构成本提案或 Hosted Desktop 迁移完成的证据。原版启动与 Hosted writer 的 Rust 替换仍需单独实现和验收。

### 隔离二进制实验

使用官方 App 随附的 0.171 CLI、全新私有配置、自己的前台进程和仅绑定 loopback 的合成模型。未启动 managed daemon，也未连接原 App、真实线程或用户凭据。

- 默认 stdio：initialize 成功，未出现命名 Unix 监听或默认 control endpoint；模型请求为零，关闭自己持有的 stdin 后自有进程正常退出。
- 显式 Unix listener：两个独立连接访问同一前台 PID；B 通过 loaded/list 与 thread/read 读到 A 创建的同一合成线程及相同 provider/cwd。
- A 进入原生命令审批时，被动 B 只能看到 `waitingOnApproval`，没有收到可回答的审批 ID。这证明被动读取尚不能替代 hosted stdio 对原 App 请求的观察。
- 仅在自有合成线程上，B 显式 `thread/resume` 后取得待确认请求。B 取消后 A 收到完成与 `serverRequest/resolved`；A 的迟到重复回答未重新启动回合。关闭 B 后 A 仍可读取，原前台 PID 代次与配置文件字节不变。

这证明显式 listener 的多连接与跨连接审批能力；不证明可以给已运行的 stdio App 增加监听，也不证明 resume 对实际任务是无副作用的订阅操作。Unix、WebSocket、stdio 的连接来源可能影响本地系统验证、App 工具、远程执行器等能力，不能只按协议方法相同判定等价。

原始只读摘要、受限探针与隔离结果保留在本轮 `.tmp/list-density-native-20261129/native/`，最终证据由本地构建归档保存。摘要不包含聊天正文、原生配置内容或凭据。

### 保护检查与既有登记竞争

前后采样中的 macOS、Windows、Linux 选定 App/CLI/网关进程及 WSL daemon 代次相同。原生 `config.toml` 和 daemon settings 摘要在保护采样区间保持；Windows/Linux 的 Bridge 设置摘要也保持。

macOS 的 Bridge 自有 `ordinary-launch.json` 出现额外漂移，不能宣称全部启动记录不变。采样前 521 字节的 SHA-256 与 `command[0]` 指向现存 Test 网关的重建 JSON 完全一致，采样后 399 字节的 SHA-256 与仅把该字段改为正式网关路径的重建 JSON 完全一致；其他键和值一致。再次只读时它已回到 Test 路径。两个隔离夹具在 14:21:59Z 和 14:22:33Z 结束，后续记录更新 mtime 为 14:28:24Z。

现有 `accounts._initialize_desktop_runtime` 自动检查在连接健康后仍调用普通启动登记；`enable_ordinary_launch` 使用各自网关的 `sys.executable` 重写同一 home 下的记录，客户端监视会再次触发准备。内容指纹与调用路径支持“既有正式/Test 双网关后台登记竞争”的高置信归因。两网关日志尾各检查 400 KB，没有找到登记专用日志；没有系统调用级 writer PID 审计，故不宣称已经直接证明哪个 PID 执行了写入。本轮没有修复、恢复或覆盖该用户记录。

后续维护应使自动健康检查保持只读；显式登记需要核验原登记归属和预期值，避免不同网关自动抢占同一个启动配置。该建议仍是提案，不在本轮修改已有生产路径。

## 备选方案

继续 hosted stdio 的优点是现有路由能够看到原 App 初始化结果、待确认请求和通知；代价是需要改变 CLI 启动入口并位于原生链中，不满足本轮更严格的目标。现有修复保留历史定位，不扩张为全功能无影响声明。

独立启动官方 daemon 能快速提供多连接协议；但当前三端观测未证明它就是 App 的 writer，且 daemon 环境、生命周期、签名祖先及连接来源能力不同。不能以同 ID 恢复代替原任务附着。

给现有 stdio 进程注入监听、改 App 包或关闭签名/祖先检查，可以绕过端点缺口，却直接违反保持原生运行链和安全检查的要求，不采用。

## 验收标准

1. 从 OS 和原生协议同时证明选中的 endpoint 属于原 App 当前同一 writer；不存在端点时不创建替代 writer，不自动重启或恢复。
2. 不安装全局 CLI 覆盖，不改原生启动参数、App 包、签名、账号/provider/cwd、CLI/WSL 的选择与环境；原任务和全部关联进程代次保持。
3. 隔离验证加入、退出、重连、审批唯一消费及未知写入边界之后，才能设计真实线程控制；真实任务的 resume 必须有单独证据和授权，不能默认作为被动订阅。
4. App 工具、Computer Use、浏览器、文件/系统授权、CLI、WSL、远程执行器、原生更新与退出等能力分别具有原生基线和回归证据。隔离 JSON-RPC 通过不能替代整套原生验收。
5. 若新版 App 没有可用旁路入口，明确记录支持范围和上游缺口，不为了看似完成而修改生产路由。

## 风险

原生 IPC 和 daemon 仍可能随版本改变。只读列出等待状态不授予审批权；第二连接初始化成功也不证明能观察或控制原 App 已加载任务。特别是 macOS App 工具授权还核验工具进程属于 App 的后代，独立且签名正确的 daemon 也可能不满足该条件。后续方案必须原样保留这一检查。

本轮原 App 已运行于此前接管链，不能通过一次被动探针建立“未接管 App”的对照基线。生产配置只记录摘要，最终保护检查的摘要覆盖其采样区间，不追溯声称首次探针之前已有完整基线。

### 历史提案关系

[共享桌面运行时提案](2026-11-08-codex-shared-desktop-runtime.md)与本篇部分重叠，但它仍考虑 stdio/CLI 覆盖与标签同步；本篇采用更严格的保持启动链边界，不将旧提案改写为已解决，也不宣称替代其全部目标。
