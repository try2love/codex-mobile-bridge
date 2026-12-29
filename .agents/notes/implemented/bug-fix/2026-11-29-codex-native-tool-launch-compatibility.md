# Agent Note: Codex 共享启动保留原生工具与持久解除接管

Status: implemented

后续[保持原生启动链的旁路接入提案](../../proposed/architecture/2026-11-29-codex-unmodified-native-attachment.md)调查更严格的 App/CLI/WSL 全功能保留目标。本篇是已知启动兼容问题的局部修复记录，不能作为全部原生功能无影响的证明；该轮调查未新增生产接入修改。

## 问题

Issue #280 的 macOS 日志包含 `dynamic_app_tools_peer_rejected reason=missing-code-signing-identity`。官方 App 的原生授权模块先检查连接者属于 App 的后代，再分别核验连接者、父进程和祖父进程的签名。原链路在官方 CLI 与 App helper 之间加入 Bridge gateway，使工具 Node 的祖父进程不再具有受信任的 OpenAI 身份。

Issue #284 的 Windows Computer Use 继承 `CODEX_CLI_PATH` 后以辅助调用方启动 `app-server`。普通启动分派器先从辅助进程的目录找内置 CLI，尚未进入透传分支便失败。显式启动还曾把 gateway 本身暴露为 CLI；原生工具保存该路径但没有私有分派变量时进入 gateway 参数解析器。停止网关并不会撤销用户环境或登录项，自动准备也可能重新安装覆盖。

后续真实官方 CLI 与工具复现还发现两个缺口。macOS 官方 `codex-cli/bin/codex` 是 shell 入口，Node 的 `spawn` 回执可能早于它的 `exec`；立刻发布的运行记录会绑定 `/bin/sh` 和旧 exec 代次，随后将正常启动误判为进程变化。Windows 辅助调用进入 Python 网关后还可能先查询图形会话身份，导致 SSH Session 0 中的原生 `initialize` 和 `--version` 失败。持久的内置 MCP 环境也可能继续引用旧 gateway 或不可变旧分派器。

Windows 共享 listener 还曾把已接受连接的认证、转换或关闭异常，当作整个 listener 的异常退出。一个被拒绝或提前断开的 peer 就可能阻止后续新连接，而已有 DesktopIPC、App 和原生 stdio 仍存活；因此网关健康或旧连接就绪不能证明新的元数据连接仍可用。

## 决策

用户解除接入后，已启动的桌面组件可以继续服务原进程。用户主动重新启用时，网关在共享初始化锁内核验当前 App、目录、CLI、运行时进程链和连接代次，通过独立连接核对端点和对端。旧组件在停用时连初始化也会拒绝，核对通过后才启用并立即握手，握手失败或代次变化就恢复本次写入前的停用状态。此路径不退出 App、不接管任务、不清除待确认请求。普通启动登记仍归原安装管理。握手中途换代保持停用，只有确实需要正常退出时才走既有空闲审计。自动维护不能撤销用户的停用选择。

macOS 使用当前选中 App 随附、未修改且通过 OpenAI Team ID 与 `node` 标识核验的 Node 监督原生 CLI。App 继续持有 gateway 的 stdin 和生命周期，gateway 继续处理原有 JSONL 路由；监督进程把原生 stdin/stdout/stderr 文件描述符直接传给 CLI，不解析或缓存消息。原生工具看到的最近三级进程为官方 Node、官方 CLI、官方 Node。缺少或无法核验该 Node 时明确失败，不降级到原来会破坏工具的启动链。

运行记录单独绑定监督进程与原生 CLI 的真实 PID、镜像、父子边和代次。监督器等待已知官方 shell 入口进入同一 App 内的真实 CLI 镜像，再发布身份；等待期间固定 fork 身份、同用户和父子边，只允许 exec 版本过渡，最终双读完整身份。每次控制操作仍重新核验全部进程，稳定运行时的代次检查不放宽。Bridge follower 退出不关闭 App 的原生 stdin；App EOF 或原生退出结束监督进程。没有修改官方二进制、授权模块、账号、provider、cwd 或端点权限。

Windows 普通与显式 App 启动统一暴露不可变分派器。明确的非 App 调用方在 C# 入口直接使用已登记的真实 CLI，不要求存在活动图形会话；App 镜像候选仍进入原有完整归属核验，只有核验过的选中 App 和默认配置进入共享 writer。外部下载 CLI 继续使用已有原生缓存选择规则。遗留的 gateway CLI 路径仅在继承值精确等于网关自身、私有 home 配置匹配且目标不是网关或分派器时透传全部原参数，不建立共享 writer。网关管理动作由其必需的 `--data-dir` 区分，保留 `cloud` 管理入口，也保留原生 `codex cloud list`。辅助执行子环境把 `CODEX_CLI_PATH` 改回真实 CLI，避免工具再次继承 gateway 路径。

Windows listener 继续要求 peer 属于同用户、同交互会话及相同网关执行文件。单连接认证、字节流转换或原连接关闭失败，只释放该连接和已创建的重复句柄，不创建 follower，随后继续接受连接；不结束已有 follower 或 App 的原生 stdin。真正的 `listener.accept()` 失败仍结束接收循环。不同正式/Test 执行文件不因共用 home 或存在相同文件名而互信。

只有用户明确重新准备接入，并经过任务空闲检查、原 App 正常停止和配置事务后，才移除内置 `node_repl`、`cua_repl` 中确定属于本接入的旧 `CODEX_CLI_PATH` assignment。归属来自匹配 App/home 的私有旧记录、不可变目录的实际内容哈希，或精确生成的私有脚本，不能仅凭文件名或路径前缀认领。其余 TOML 字节、未知定制和其他 MCP 服务保持。编辑后验证解析结果仅少了目标键，写入前再次比较文件身份与字节；这能检测编辑期间的漂移，不承诺与任意不协作外部编辑器之间具备内核级原子 CAS。被动读取和自动准备不执行迁移。

文件比较保留原 `stat_result` 的设备、inode、模式、链接数、uid、gid、大小以及修改和变更时间，后两项使用纳秒值；只排除访问时间。NTFS 可以在本次 `read_bytes` 后更新访问时间，不能把自己的读取误报为外部编辑。实际内容变化、同字节原子替换、权限或身份漂移仍拒绝写入，符号链接边界不变。

删除旧值是官方配置重建的前置步骤。正常启动后，官方运行时选择器重新选择平台 CLI，内置 MCP builder 显式填充 `CODEX_CLI_PATH` 并通过 `config/batchWrite` 重建配置。它可能再次写入当前不可变 launcher，因此新 launcher 的辅助透传也必须正确。不能只凭删除键声称工具已恢复，也不能假定通用 MCP 环境白名单会继承该变量；当前 Mac 的 `env_vars` 没有列出它。本轮不迁移当前正在运行的 Mac 配置。

本地 TOML 编辑器位于已有 `desktop_runtime.py`，不进入可整体注入 SSH 主机的 `configuration.py`。后者继续只提供无需本地包的配置识别；远端没有 Python 3.11 `tomllib` 或已安装 `bridge` 包时，也不能因本地初始化功能新增导入而中断目录读取。

共享账号面板提供“解除桌面 App 接管”。同一初始化锁下先持久保存 `enabled=false`，再停用普通分派配置，并只在当前环境仍等于本次安装值时恢复已记录的原值；Windows 保留原 registry 类型及未展开文本。macOS 只删除仍归本接入所有且内容未变化的登录 plist。其他工具的新环境或登录配置保持不变。旧版本没有原值记录时，只清除能核验归本接入所有的覆盖，无法重建未知历史值。

解除操作不退出当前 App 或终止原任务；自动准备、显式启动环境和新控制连接读取持久停用状态，不自行重新登记。完全退出并重开 Codex 后恢复原生启动。用户明确选择重新初始化后，优先恢复同一原生组件。确认没有可复用连接时，才进入既有的任务检查和正常重启流程。

## 验证

- Windows 的两个生产入口回归先复现 `bundled_cli` 的同一异常，修复后验证辅助进程、下载缓存、透传环境和零 writer；另覆盖显式 dispatcher 与遗留 gateway 入口。
- macOS 延迟 shell 的红测先观察到 `/bin/sh` 被提前发布。修复后，真实官方 CLI、原生 `codex-app-tools` 插件和安装包 `authorizeSocketPeer(false)` 在隔离后代链中通过；CLI 初始化前后完整代次一致，`tools/list` 无错误、原生签名授权为真，模型请求为零。夹具使用自有 socket 和合成临时线程，没有连接真实 App 工具端点或恢复真实任务。
- 隔离签名夹具调用安装 App 的原生 `authorizeSocketPeer(false)`：未受信任祖先返回拒绝，使用生产监督实现返回 `authorized=true`。所有进程与 socket 均由夹具创建，不连接正在运行的 App。
- 监督进程回归验证二进制字节透传、真实 PID、原生 EOF、签名失败前置、进程代次与父子边。解除回归验证原环境恢复、第三方变化保留、并发变化不覆盖、登录项归属、自动准备停用和显式重新启用。
- 新 Swift 分派器编译成功；独立辅助调用方在停用配置下仍收到原始 initialize 字节，子环境使用原生 CLI。没有更改真实 GUI 会话环境或用户登录项。
- 196 项定向 Python 回归、164 项账号与客户端 Node 回归、模块边界和笔记格式检查通过。笔记链接全树检查仍报告已有的 `2026-11-12-chat-media-playback.md` 示例链接“本机路径”，本次新笔记链接均可解析。
- 安装包内真实 CLI 的 4 MiB loopback smoke 通过历史、发送、重连、编辑、中断与审批取消，配置文件字节不变。夹具明确使用合成 Python App 父进程和已核验的官方 Node，不把它当作真实 GUI 或手机验收。中断前按当前原生 `turn/started` ID 等待 Bridge 同步，避免把上一轮的短暂 `inProgress` 当作本轮就绪。
- Windows 实机使用现有 .NET Framework 编译当前 C# 入口。修复前 Session 0 中的不可变分派器没有返回 initialize；修复后同平台的官方 CLI `initialize`、`--version` 均成功。注册表、原配置和现有 App/daemon 未被探针修改或重启。完整 Computer Use 交互、普通 App 新启动后的官方配置重建，以及安装包部署验收仍需分别验证。
- 安装 App 的纯 MCP builder 隔离求值确认它显式填充当前平台 `CODEX_CLI_PATH`；这是配置生成证据，不等同于真实 App 重启和工具操作验收。
- 本轮 156 项定向 Python 回归通过，包括原生 `cloud` 与网关管理分流、手动迁移时序、私有归属、TOML 字节保留，以及真实 `RemoteCatalog._source()`、`RemoteCliModels._source()` 在禁止 `tomllib` 和 `bridge` 导入的隔离解释器中加载。后一项先复现顶层依赖破坏 SSH 的红测，再将本地编辑器移出可注入源码后转绿，原资源 AST 契约保持。
- 2026-11-30 Windows 新 Test 实际准备首次被原有任务状态审计拒绝；复用用户已明确授权的正常关闭范围，经现成 `acknowledgeUnavailable` 恢复入口再次执行完整审计后，原 App 正常退出。随后旧文件比较在 MCP 迁移处失败，App 尚未重开。只读 `stat → read_bytes → stat` 实证仅访问时间改变，设备、inode、模式、大小、修改和变更时间及配置字节均相同；私有旧访问时间夹具也复现同一条件。此结果定位的是迁移自身的访问时间误报，不是第三方内容修改。
- 真实 `repair_native_cli_environment` 回归先在仅模拟 NTFS 读访问时间变化时失败，排除访问时间后转绿；相同字节、保留修改时间但 inode 已更换的原子替换仍拒绝，既有外部内容漂移回归继续通过。账号初始化、原生环境迁移、SSH 资源注入和 CLI 分流共 75 项定向测试通过。在该修复尚未打包时，Windows 为 `preparation=pending`、没有活动 owner，不能把源码测试计为新 App/MCP/WSL 链已通过。原独立 Windows daemon、WSL daemon 及 stable/Test 网关代次和绑定语义保持，Mac 链未操作。
- 随后的 Windows 3002 实际部署后，使用新请求、无额外 acknowledgement 的生产准备入口恢复完成。实机链为原官方 App、其 utility、新不可变 dispatcher、新 Test adapter、原官方 CLI；SSH Session 0 中该真实 dispatcher 的 `--version` 和 `app-server initialize` 成功，返回 Windows 平台和原 home，EOF 正常退出且未替换活动 owner。TOML 除两内置 MCP 区外完整语义、原生认证身份、两网关绑定及原独立 Windows/WSL daemon 代次保持。`node_repl` 实际写入当前 dispatcher，`cua_repl` 没有该键；未把它算作完整工具交互验收。
- 两次相隔 167 秒的 Windows 采样中，活动代次、settings、ordinary-launch、preparation 和 takeover 的 SHA、mtime 均相同，普通入口指向新 Test。未连续监视，不能据相同采样值排除中间 ABA；Mac 另有正式/Test 普通入口切换的实证，未据此归因 Windows writer。刷新后的独立 desktop entry 报告 Test 原生连接就绪、正式版原生连接未就绪；聚合 connected 可以来自 WSL，不能替代这一检查。准备提示 waiting 在恢复前已出现，但没有正式版恢复前的 fresh nativeConnected 基线，不能断定其当前限制是新增回归或已存在。
- listener 隔离红测直接执行实际 `serve` 入口：合法已有连接、被拒绝或断开的连接、后续合法连接按顺序进入；修复前后续合法连接未被接受，修复后恢复，同时保留已有连接、原生 stdin 和错误 peer 拒绝规则。原连接关闭失败会释放重复流；真正 listener 失败只退出接收循环，不重试或提前关闭原生进程。相关 139 项测试中 135 项通过、4 项 Windows 实机 RPC 用例在 Mac 宿主跳过。未向真实 App pipe 注入坏 peer；该错误是确定的源码缺陷，实机哪个 peer 是否曾触发它仍未证明。

## WSL 边界

Windows 官方 App 的 `K.connect → Z` 先处理 `hostConfig.codex_cli_command`，随后检查 bare CLI override，再依次检查带路径的 `CODEX_CLI_PATH`、`resources/codex`、`resources/app.asar.unpacked/codex`、`resources/codex-linux` 和开发树 `repoRoot/cli/codex`。`el` 实际使用 `executableName="codex"`，同时处理 `codex-code-mode-host`；它调用的资源 resolver 只负责哈希、复制和缓存，不在这条选择链中下载 Linux CLI。显式 Linux 命令继续由官方 WSL 启动流程执行，不经过本接入的 Windows 分派器。

上述 local 选择链不覆盖新版官方 App 独立的显式 WSL 路径。安装包中的 `eD1/eDX → ensureWslCodexVersion → WslTransport.connect` 使用 Linux 命令；已有受支持的 Linux CLI 时直接保留它，缺失时先通过 Windows CLI 的 `--version` 发现版本，再从官方 release metadata 验证并准备相应 musl 组件。本地 resources 缺少 Linux 文件不能证明这条现代路径不可用。真实旧/新 helper 的版本发现结果与未改写的官方编排函数组成的 10 项隔离重放通过，验证到资产选择、URL 和 digest 检查后主动停在下载之前；没有下载或安装二进制，也没有连接真实 App WSL。该证据不替代原 distro/cwd/auth、审批与工具的实际验收。

本机 Windows App 26.1120.6357 的上述资源候选和默认 `CODEX_HOME/bin/wsl` 缓存缺失；实际 bootstrap 的 `repoRoot` 已核实为 `resources`，其中 `cli/codex` 也不存在。这仍不能推断整台机器没有 Linux CLI，或新版显式 WSL 不可用。已有 WSL daemon 使用独立的 0.164.0 分发；隔离重放证明该版本满足新版准备流程的版本门槛，但尚未验证真实 App 选中它，不能借它冒充原 App 后端。

真实隔离探针证明：从 WSL 执行旧 Windows launcher 会返回 `platformOs=windows`，构成错误后端回退。当前 launcher 对实测父进程为 `wsl.exe`、没有原 Linux 绑定的调用明确拒绝，返回 127，不再默默执行 Windows CLI。这也拒绝在 WSL 中显式执行该 owned launcher 的 `--version`；它不是通用 Windows CLI 入口。直接执行原生 Windows `codex.exe`、直接执行已有 Linux CLI，以及官方显式 Linux `codex_cli_command` 不受该 guard 分派。

修复后的 WSL guard 探针没有 initialize 响应；独立 Linux CLI 对照返回 `linux/unix`，原 daemon 674 的映像与启动代次前后相同。前者是拒绝错误回退，后者是独立 CLI 对照，均不能作为 App WSL 共享接入成功。普通 App 的 WSL 默认选择、原 distro/cwd/auth 双 home 保留以及其他 WSL 启动器仍未完成验收；本篇不宣称 WSL App 已完整修复。

## 备选方案

重签 Bridge 看似改动少，但无法获得官方 OpenAI Team ID，且会改变用户应用身份。关闭原生签名或祖先检查会削弱原生工具边界，不能作为兼容修复。停用共享连接可以恢复工具，但无法同时保留双端能力，因此仅作为用户可选择的恢复操作。改写官方 App 或插件配置会引入更新、签名和用户数据迁移问题，不采用。

## 影响

同一 App 拥有的原生运行时继续服务桌面和 Bridge，并保留原生工具的签名约束。macOS 增加一个监督进程及其身份回执；要求安装包保留可核验的原生 Node。已运行的旧链不会被修复代码热替换，其现有工具错误必须与新链的隔离验证区分。Windows 辅助调用不再被错误地当作桌面 App，但实际 Computer Use、官方重建链和安装器仍需在最终包部署后验证；WSL App 默认启动仍有明确缺口。停用状态独立于网关实例持久保存，更新或自动启动不会覆盖用户的解除选择。

## 历史笔记核对

- [普通 GUI 启动](../feature/2026-11-22-codex-ordinary-launch.md)：部分取代接入停用后继续保留启动覆盖的行为，保留不可变分派器、第三方覆盖和正常初始化的约束。
- [Windows/Linux 普通启动](../feature/2026-11-22-codex-windows-linux-ordinary-launch.md)：保留安装身份与默认配置边界，补充辅助调用透传；Linux 菜单机制不在本次解除操作范围内。
- [宿主进程接入](2026-11-21-hosted-codex-desktop.md)：保留同一 stdin、状态与审批路由，macOS 在 adapter 与原生进程之间增加可核验的监督身份。
- [共享运行时提案](../../proposed/architecture/2026-11-08-codex-shared-desktop-runtime.md)：仍有独立的未完成目标，不因本次兼容修复删除或归档。
