# Agent Note: 以原生数据删除为准的 Codex 共享接入

Status: implemented

2026-12-18 当前状态：本篇早期“独立 Codex 配置、VS Code 与 Linux 保留原接入”仅描述当时 Python Direct CLI 迁移边界；Python Gateway 的 Direct Codex 会话连接、恢复、创建与写入现已退役，见[Python Direct Codex Gateway 退役](../simplification/2026-12-18-python-direct-codex-gateway-retirement.md)。本篇关于 Codex App 共享 runtime、原生身份与元数据写入的决定仍有效。

后续[普通启动登记独立修复](../bug-fix/2026-12-01-persistent-codex-launch-repair.md)只维护未来启动入口，继续遵守本篇唯一 writer 和原生数据边界。

后续[普通 GUI 启动自动接入](../feature/2026-11-22-codex-ordinary-launch.md)部分取代本篇仅网关启动才共享的限制；原 App 持有、身份与事务规则保留。

## 问题

原 App 持有父聊天时，独立元数据进程无法创建附属聊天或删除目标。此前隔离实验已经证明共享运行时能够执行这些操作，但原 App 打开的侧边标签没有外部关闭接口。要求同时关闭原 App 标签会阻止交付已经可用的数据操作。

## 决策

用户确认以目标原生数据真正删除为准，不以关闭原 App 已打开标签作为阻断条件。本决定部分替代[共享运行时与标签同步提案](../../proposed/architecture/2026-11-08-codex-shared-desktop-runtime.md)的验收边界；旧文保留原始证据和标签限制，不将其改写为已经实现标签同步。

默认本机 Codex 的账号管理复用现有控制流程，提供显式的原生连接初始化。先核验已安装 CLI 的 Unix transport 和 proxy 能力，再核验任务、默认配置目录和唯一 App 进程，正常退出后通过原 App 支持的 CLI 路径配置启动透明适配器。不修改原 App 安装包，不复制账号，不直接写原生数据库。macOS 使用本篇的 Unix transport；Windows 使用[原 App 持有的共享 stdio](../bug-fix/2026-11-12-windows-native-side-chat-writer.md)，其生命周期和实机证据单独记录。独立 Codex 配置、VS Code 与 Linux 保留原接入。

初始化的任务保护按[Desktop 生命周期范围与核验期限](../bug-fix/2026-11-10-desktop-initialization-task-audit.md)区分已核验的独立 native CLI 和原 App owner；账号切换保护不收窄。历史候选的 owner 与快照核验有界并行，并共享绝对期限；未知状态仍拒绝重启。

Mac 适配器由原 App 持有，保留原始初始化与其他配置，仅将主要运行时的 stdio 转为同用户私有 Unix socket。其他 CLI 命令、启动配置探测和辅助初始化透传。Bridge 只在用户明确创建或删除时临时连接同一个运行时；断开该连接不结束原 App。配置只有在由网关启动 App 时生效，已配置但普通启动未共享时明确拒绝另起 writer。默认 macOS 与 Windows 创建侧边聊天还要求先初始化：未配置时提前明确提示“账号管理 → Codex 原生会话连接 → 初始化连接”，不启动独立运行时，不重启原 App，不把尚未提交的操作记作未知写入。其他历史元数据操作保留未初始化时的原路径，避免阻断尚未被原 App 持有的历史删除。Linux 及独立配置的元数据路径不变。

## 身份与事务

- 配置和运行记录使用私有权限及原子写入。socket 所在目录为 0700，实际 socket 为 0600。兼容原生将广告路径链接到 `/tmp/codex-daemon-UID` 的形式：对规范化父目录与文件名的 OS 路径字节计算 SHA-256，严格校验链接目标、保护目录权限及 socket 身份；不修改链接或真实 socket 权限。握手前后校验 inode 与进程世代。
- 运行记录绑定配置目录、App、适配器、原生进程世代和 socket。启动中与就绪分开；启动结果未知或子进程仍在时不启动第二个 writer。原 App 退出时正常终止所属运行时，不强杀。
- 同一配置目录的初始化、账号切换／恢复与元数据写入使用同一按需互斥，覆盖连接、操作、断开，避免生命周期操作打断写入。产品以单网关为设计前提；Release 与 Test 并行仅为验收环境，锁不增加常驻监听。GUI／IPC 退出后，有界等待适配器和原生运行时正常收尾，再写配置或启动；超时不覆盖账号、不自动回滚重启、不强杀。
- 创建与删除继续复用既有权限、任务、后代范围、确认与持久账本。明确未发送可重新确认；已发出但结果未知不自动重放、不降级到另一个运行时。
- 成功后只发送真实 Bridge 身份的 attached 查询缓存失效通知。不伪造原生 owner、归档或删除广播。原生数据及历史存在性核对决定删除结果，原 App 未关闭的空标签是已知显示限制。

## 备选方案

独立短期元数据进程改动最小，适合未被持有的历史，历史元数据操作未初始化时仍保留原有路径；侧边聊天创建先取得父聊天实时 owner，独立进程无法解决该 owner 的 active writer 冲突，因此默认 macOS 侧聊必须初始化共享连接。全局 WebSocket 地址可以省掉适配器，但已安装原 App 会禁用部分本机 IPC/协调，因此不采用。通过修改原 App 界面或伪造事件关闭标签会扩大维护和身份风险；用户已接受以真实删除结果为准，不采用。

## 验证

源码生产路径在 macOS 原 App 26.1103.41825（原生 CLI 0.167.0-alpha.3.2）通过隔离验收：用户打开父聊天并取得真实 Desktop owner 后，`fork_attached` 创建附属关系；Bridge 断开重连保持同一运行时；`delete_native` 后原生列表、数据库与 rollout 均不再存在目标；父聊天及 owner 保持不变。隔离 App 正常退出后运行记录清除，主 App 未退出。仅向 127.0.0.1 固定回显发送一次种子输入，无真实模型调用。

针对运行时身份、私有原生链接、启动失败记录和消息容量的 32 项回归通过；新增退出等待、超时保留与仅配置后等待的 3 项测试通过，账号生命周期锁及受影响切换／恢复路径通过定向回归；账号 UI 的 67 项测试已通过且源码未变，不重复执行。此前用户已确认 Bridge 创建的原生侧边聊天能在隔离原 App 查看；真实删除成功后打开标签残留的限制保持不变。代码提交 `85b3f87` 的 Mac Test `2.2.0-test.20261108.rc4` 已签名、安装并运行于 8788：冻结网关在禁用全部 Agent 的独立资料下 1.527 秒就绪，认证与网页资源哈希一致并正常停止；冻结适配器在隔离原 App 中读取原测试历史、断开重连保持同一运行时、正常退出完成收尾，未发送模型消息。安装保留 36 个受保护配置文件及 rc3 回退包，局域网与固定 HTTPS 均返回最终资源和原认证边界。主 App 接入仍为未初始化，因现有运行与待决策任务而未重启；不将成品安装等同于主 App 已切换。

2026-11-10 只读检查确认当前主 App 仍未配置共享连接，已安装 `/Applications/ChatGPT.app` 的原生 Unix transport 与 proxy 能力可用。使用全新隔离 `CODEX_HOME` 和合成父聊天，保留一个真实原生 runtime 的父 writer，精确复现独立元数据进程的 `already has an active writer`。随后经真实适配器和生产 `_desktop_metadata_operation`、`fork_attached` 创建附属子聊天；父状态和运行时进程身份保持，Bridge 断开重连读取相同子 ID，夹具 owner 正常 EOF 后运行记录清除。该实验没有 GUI、真实账号或模型请求，不能代替用户清空任务后对主 App 的显式初始化及双端交互验收。服务回归同时覆盖未初始化不提交、同一操作 ID 在初始化后成功、未知结果不重放，以及旧历史元数据路径和其他平台路径保持。

## 影响

共享模式新增一个由原 App 持有的透明适配器和本机字节代理，有额外进程与序列化开销；未初始化时不运行它们，未新增后台轮询。初始化需要原 App 空闲并正常重启一次。当前主 App 尚未切换；跨平台和普通外部启动自动沿用共享设置不作为已通过项。

## 历史笔记核对

[原生侧边聊天](../feature/2026-11-07-native-attached-side-chats.md)与[永久删除](../feature/2026-11-07-native-session-deletion.md)部分重叠，保留原生关系、确认和账本规则并互链。[VS Code 共享 owner](../bug-fix/2026-11-03-vscode-shared-owner.md)是另一条通道，保留。旧共享运行时提案只被部分替代，保留其原始界面同步证据；CLI、SSH 与归档笔记不在本次变更范围。

## 启动时准备

[自动准备原生连接](../feature/2026-11-12-native-runtime-startup-preparation.md)部分取代本篇仅手动初始化的入口决定。已共享直接复用；未共享在确认空闲后正常准备，未知事务不自动重放；本篇的传输、身份、写入与数据删除边界保持。

新版由 utility host 持有运行时的接入见[宿主进程与旧 IPC 并存](../bug-fix/2026-11-21-hosted-codex-desktop.md)。保留同一原生 stdio writer 和经身份核验的私有控制/元数据端点；旧本机 `codex-ipc` follower 现已由[移除旧本机 Codex Desktop IPC 兼容](../simplification/2026-12-17-codex-desktop-retire-legacy-local-ipc.md)退役，原生聊天与配置数据仍按本篇规则保留。
