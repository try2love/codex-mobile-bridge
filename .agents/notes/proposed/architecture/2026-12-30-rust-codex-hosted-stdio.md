# Agent Note: Rust 承接 Codex Hosted Desktop 的同一 stdio writer

Status: proposed

[桌面重新承载网关与原生会话](2027-01-01-rust-desktop-gateway.md)承接本轮同进程网关、跨平台 Hosted 初始化和 Windows 交付。下文保留本篇独立理由与原验收范围；当前扩展能力和现场验收缺口见该记录。

## Problem

原 App 默认 stdio 没有可共享的控制端点。另启 daemon 或把显式 Unix listener 当作 stdio 等价连接，都无法证明当前 App 的执行者、审批分发与工具能力保持一致。[Rust 运行链切换](../../implemented/process/2026-12-30-rust-runtime-cutover.md)已移除旧启动器，原 App 的实际生命周期和权限仍需单独核验。

## Proposal

将现有透明 stdio 路由及其同进程控制迁入 Rust，保留原 App 的实际原生参数、初始化和 stdout 协议。一个 App 仅持有一个原生子进程，App 是唯一初始化者。Rust 自己的请求使用独立编号空间，其响应不得进入 App；原生通知和审批继续交给 App。实现当前 app-server schema，按实际握手、进程归属和所需能力执行。

路由核心必须区分发送前拒绝与可能已发送后的未知结果。超时与断线均不重放，迟到响应只丢弃。App 和 Bridge 对同一原生审批至多响应一次；Bridge 必须按原生 thread、turn、请求编号及当前来源核验，不能用磁盘历史构造审批。只读请求不得初始化、恢复或启动线程。

Windows 私有端点必须核验当前用户、双方内核报告的进程身份、原 App 与适配器和原生子进程的关系，以及资料目录和原生进程代次。已有 Tauri 写入门禁与未知回执继续适用，私有 provider 连接不作为桌面 Gateway 或通用管理端口。关闭 Bridge 控制连接不结束 App 或原生 writer；App stdin 结束后才正常关闭其自有子进程。真实 App、打包及升级验收前不替换现有用户启动器。

Tauri 的显式会话接入按本机索引中的来源选择运行时，浏览器不能提供来源、进程或端点：Desktop 只接受 Hosted 证明，CLI/IDE 只接受原生 socket 证明。Desktop 仅接入原 App 已加载的线程，不发送 `thread/resume`，也不占用该原生写操作的恢复回执；未加载的线程直接拒绝。被动状态与活动 turn 读取遵循相同的来源选择，不因另一个 daemon 恰好存在而报告已接入。每次接入和写操作继续即时重验 owner，显式断开只释放 Bridge 自己的连接。

`codexSessionDetach({thread})` 在全局写门禁与接入锁下移除 Hosted 本地连接，重复断开可安全返回。它不接受停止、退出或路径字段，也不用于 CLI/IDE 的原生挂起。Hosted 不出现在 CLI 连接释放列表中，因为共享 stdio 订阅和进行中的任务归原 App 所有；停止任务继续使用单独的原生 turn 核验与写入回执。

原版账号页的默认 Desktop 入口、模型目录、额度和资料诊断也必须选用同一 Hosted writer，不能因同 home 的 CLI daemon 存在而读取后者。运行时来源由 Rust 宿主确定，网页不得传入；已登记独立目录沿用现有原生服务身份规则。Rust Codex 的账号读取器默认仍为 CLI，Linux CLI Gateway 不随桌面接线切换。会话模型及 Skill 目录按本机索引中的会话来源选择运行时；读取前后重验 owner，并在成功或失败后释放私有连接。原生额度只允许当前 `account/rateLimits/read` 只读方法，不增加登录、刷新令牌或凭据导出权限。

Windows 普通启动组件使用选定 home 下的私有 `bin/<sha256>/bridge-codex-hosted.exe` 副本。复制前后核验摘要、私有 DACL 与目录对象，运行中不替换该副本。登记仅修改当前用户的 `CODEX_CLI_PATH`，保留原值的字符串类型；同一用户各 home 的登记和解除在受保护的内核互斥锁下串行。先持久化意图，再条件写入环境，最后发布完成记录；中断后按已保存的期望值核对，不能覆盖第三方改动。解除只恢复仍属于本事务的环境并撤销新的 Bridge 接入，不结束原 App 或其任务。

普通启动器从自身私有内容目录定位配置，仅当原 App、所选 home、SQLite home 与启用记录一致时承接 stdio。其他 App、CLI、辅助命令和资料目录按原参数交给选定原生 CLI，不发布私有控制端点；这不是旧协议回退。登记、解除和组件准备具有 Rust 入口及隔离验证。原版初始化已接冷启动和现成连接复用；官方 App 与安装验收仍单独保留，不能由注册表用例推断完成。

解除接管先持久化禁用状态，再条件恢复环境。运行中的适配器在有界轮询内关闭私有 listener、既有 Bridge 连接和本代 active 记录，继续转发原 App 的 stdio，不能结束原生 writer。原版账号页的运行时管理与账号修改分开授权：Rust 宿主仅为默认本机 Desktop 签发运行时能力，独立目录和网页自报路径不能取得该权限；初始化请求另外核验 UUID、任务确认和固定程序选择；尚无 Hosted 证明的运行中 App 仍须先正常退出，不能由解除权限取得重启授权。

## 原生参数与运行契约

Windows 官方 App 会在 `app-server` 前后传入配置。Hosted 只识别完整的 `-c key=value`、`--config key=value` 和 `--config=key=value` 参数，保留原参数顺序和值。类型判断不在任意位置搜索子命令名，避免把配置值、代理或 daemon 当成 stdio。只有默认 stdio 或唯一的显式 `stdio://` 监听进入同一 writer 的核验，其他 CLI 调用照原样转交且无控制端点。

隔离验收使用本机登记的官方包及其独立副本，核对 GUI、CLI 和 app.asar 摘要，使用临时 home、独立 Electron 数据及仅回环的模拟提供方。首次使用向导只属于该测试副本。生产退出仍要求原 PID、创建时间、用户、窗口与唯一菜单项，不能把初始化刚完成时的空页面或按钮关闭当作正常退出。

Windows 本机 App 的[新建模型选择和空聊天](../../implemented/feature/2026-12-20-rust-tauri-codex-session-create.md)都应使用已接入的原 App。独立 CLI 可以同时运行并共享主目录，单凭路径、模型名或客户端名称无法确认原 App 持有新建线程。选择目录和创建回执必须绑定同一原生进程与连接代次。解除接入后，即使同目录的 CLI 仍可用，也必须拒绝 App 新建。CLI 项目仍走独立服务。

发行包的原生连接组件固定在宿主旁的 `resources/codex/bridge-codex-hosted-windows-x64/`，包含同 Cargo 版本的 Windows x64 EXE 和摘要清单。宿主不得从 PATH、网页字段、环境覆盖或开发目录寻找替代组件；准备前核验固定协议、版本、架构、长度、SHA-256 与单链接普通文件，并持有禁止写入和替换的映像句柄直到私有副本准备结束。Windows 包清单使用新格式明确携带这两个文件；已有安装和恢复事务仍按各自精确文件树核验，不能把安装格式兼容变成 AI 协议兼容。

初始化入口复用原版确认和任务门禁，由本机宿主解析已选择的官方 App 与其内置 CLI，再准备私有组件和登记下一次普通启动。原 App 的正常退出、重新启动及未确认结果必须保留独立证据，不能因组件出现在包内就宣称官方 App 初始化或安装验收完成。

初始化的冷启动路径先核验默认 home、程序选择、随包组件及未决写入，并持有共享生命周期锁。宿主只从所选 App 的 `resources/codex.exe` 定位原生程序，不从 PATH 或另一个安装借用 CLI。已有同 writer 连接优先复用；尚无受核验连接而 App 仍运行时，仅在绑定目标的二次确认、最终审计及完整正常退出之后继续。启动前把 UUID、资料对象与程序意图摘要写入私有 SQLite 回执；提交后超时或断线不重放，后续只能凭同一来源的连接完成回执，或在完整核验 App 和原生进程均已退出后结束该次未知操作，再要求一次新的显式确认。该回执与会话写入一起阻止账号变更。默认客户端停用只撤销 Bridge 接入，不结束原 App；重新启用只登记后续普通启动，并重新核验私有记录仍指向当前选定 App 和它自己的内置 CLI，程序选择已变化则要求重新确认初始化。启动 App 仍走单独确认的初始化入口。残留 active 记录只在记录中的全部 App、utility、适配器和原生进程代次均已退出后允许一次显式冷恢复，当前进程缺失不能替代该检查。

未接入 App 的正常退出沿用绑定目标的二次确认边界：第一次初始化只签发五分钟、单次使用的随机确认，展示无法读取当前 App 全部任务的具体缺口；不把网页的 `tasksConfirmed` 或裸 `acknowledgeUnavailable` 当作绕过授权。确认绑定初始化 UUID、资料对象、程序及内置 CLI、完整原代进程树与命令摘要、原生配置和认证字节。消费确认后重新核对上述事实、已知 live 任务、审批和未决写入；已知忙碌、读取结构不完整或身份变化都拒绝，不能由二次确认放行。只有仍相同的未接入目标可调用现有 UIA 正常退出原语。调用前持久化共享 `normal-quit.json`，包含 App、renderer 与内置 writer 的全部进程代次；未知退出不重发，跨宿主重启仍阻止启动和账号写入。仅明确未派发且记录逐项相同才撤销本次提交。全部原代进程和所选映像均已退出后才进入既有冷启动事务。旧 Hosted 记录或无法归属的内置 CLI 仍要求在电脑端核对，不猜测其 writer。

`rust/codex/src/hosted/` 包含透明路由、固定版本的私有控制协议和客户端。`AppServerClient` 用内部 transport 区分已有原生 socket 代理与 Hosted 控制连接，业务请求继续走同一接口。原始传输的接入与包装构造器仅在 Codex crate 内可用，外部消费者通过完成 OS 核验的 `HostedEndpoint` 连接；静态边界检查禁止重新公开无核验构造。Hosted 客户端不拥有原生进程；关闭它只能结束私有连接。原 App 的 initialize 结果与随后同一 stdio 的 `server/diagnostics` 共同签发原生身份。私有连接不能重新 initialize 或 resume 线程。

Windows 候选 `bridge-codex-hosted` 直接接受原 App 的 stdio 参数，以 Rust 运行时持有唯一原生子进程。非 app-server CLI 调用按原参数转交选定原生程序；只有通过已选 App 父进程核验的 stdio 调用才能公布控制端点。准备命令只写选定 home 下的 `bridge-rust-hosted`，不改变用户环境、快捷方式或旧安装。普通启动的组件准备、登记与条件恢复已有 Rust 入口；原版账号页已接只读查询、运行状态及确认后的解除接管。Windows ZIP、NSIS 载荷、精确升级回滚树和卸载清单均已接入同版本 Hosted 组件；初始化按钮和默认客户端开关已接入 Rust；冷启动及现成连接复用已通过隔离原生专项。未接入 App 的正常退出已接入绑定确认、共享退出回执和完整进程退出观察；官方 App 隔离副本已验证真实菜单和进程退出，用户普通启动登记另验。

私有记录使用受保护的当前用户独占 DACL、固定文件名、链接拒绝、目录句柄和单 writer 字节锁。记录保存 App、可选 utility host、适配器、原生子进程及资料目录对象。内核报告的管道 PID、会话、SID、映像和创建代次与记录交叉核对；不能用 hello 里的自报 PID 授权。Windows 普通盘符路径与带扩展前缀的规范路径先统一，再比较映像，PID、代次、SID 和父子关系仍须精确相等。

控制握手只接受 `cmb-codex-hosted/1`、本代令牌和本代原生身份，不提供旧版本协商。每连接同时最多 128 个请求、最多使用 4096 个编号；编号不能重复。原生审批按当前 thread、turn 和类型化原生编号消费，重新连接只接收路由器仍保存的实时待处理请求，不能用磁盘历史补造；握手快照与同一实时请求的重复通知在客户端去重。App 新一代初始化会撤销旧控制连接并清空旧审批。

缓慢或丢失的私有连接不能阻塞原 App 路由。控制端点写入超时会关闭该控制连接；已向原生提交的请求保持未知，不自动重发。App 的 watch 状态只有在身份实际改变或通道关闭时撤销端点，克隆 receiver 已存在的未读通知不代表新一代。App EOF 后先关闭私有连接、删除本代记录并回收自有原生子进程，再结束候选进程。Windows Tokio stdin 的阻塞读取不能靠 runtime 析构取消，因此专用启动器在上述显式清理结束后直接使用已确定的退出码结束进程。

平台静态护栏仅在 `codex_hosted_pipe.rs` 和私有 ACL 原语 `codex_private.rs` 放行此原 App provider 的管道类型，同时检查固定命名空间、双向内核身份、会话和 protected DACL。桌面与 CLI 的管理 IPC、HTTP listener 和 Gateway 禁令继续生效。这个局部 provider 接入对[桌面命令宿主](../../implemented/architecture/2026-12-20-rust-desktop-command-host.md)中允许的私有连接只承载同一 App 的 Codex 请求。

## Windows 同次进程核验

在原生专项中，账号、模型和 Skill 读取阶段耗时 38.88 秒。一次控制请求在握手、派发和回执前分别核验，每次又为 App、可选 utility、适配器和内置 CLI 各做一次系统进程枚举。逐个枚举还会从不同时间点拼接父子关系。

同一轮核验使用一份新建的 Toolhelp 快照查询已知 PID 的父进程。每个目标在枚举前后仍须由系统句柄确认创建代次、完整映像和用户 SID，另验当前会话、长短文件名、父 PID 和创建顺序。缺项、重复、代次变化及读取错误均拒绝。下一次握手、心跳、派发和回执各自重查。短期缓存会留下退出后仍可操作的时间窗口。停止态盘点仍需查全同名候选，不能用已知进程集合证明其他实例已经退出。详见[进程身份快照](../../implemented/architecture/2026-12-21-windows-codex-process-snapshot.md)。

## 冷恢复与执行器收尾

显式冷恢复在私有 writer 锁内读取旧 active 记录，逐项确认 App、utility、适配器和原生进程的原代次均已退出。组件安装及 settings 写入完成后，才按原字节条件删除旧 active；活代、未知代次、无效记录或准备失败均保留阻断。否则，等待新 App 就绪时会把已退出代次的身份错误当作本次启动失败。将发现错误一律忽略虽然能继续等待，却也会隐藏来源或权限变化，因此不用于恢复。

转发正常结束和协议错误都结算本次持有的原生子进程，再返回结果。解除 Bridge 接入仍等待原 App 的 stdio 生命周期，不能借此结束 writer。候选 EXE 在转发、私有连接及子进程收尾后显式调用 `shutdown_background`，随后结束进程；不能先隐式销毁 runtime 再期待 `main` 到达 `process::exit`。当前 Tokio 1.54.2 的 stdin 使用不可取消的阻塞读取，默认析构可能一直等待。依据为 [Tokio stdin](https://docs.rs/tokio/1.54.2/tokio/io/fn.stdin.html) 与 [Runtime 关闭](https://docs.rs/tokio/1.54.2/tokio/runtime/struct.Runtime.html#method.shutdown_background)，本机同版本源码已核对；Context7 在本次解析时返回月度额度耗尽。

原生 EOF 专项让 App 保持输入管道打开并仅写入半条 JSON，原生夹具分别正常退出和输出错误帧；候选必须在限定时间内回收该子进程并退出，且不能发布未初始化端点。生产冷启动专项继续使用实际当前 CLI；测试 App 自己也在子进程收尾后关闭 runtime，并在 EOF 期间持续读取通知，避免夹具的阻塞管道或 runtime 析构妨碍进程退出。没有延长生产 RPC 或未知启动时限。

## 回执先于断开到达

官方 App 的隔离测试曾在第二次发送时得到 `unknown`。独立的双工流测试复现一种丢失回执的时序。读取任务已把同一连接、同一请求编号的完整响应交给等待方，然后读到 EOF。等待方恢复执行时，响应和关闭通知都已就绪。Tokio 默认随机选择先轮询的分支，先处理关闭会丢弃已经交付的结果。没有该次官方 App 的逐帧记录，无法判定当次失败是否由此引起。

Hosted 私有控制和 CLI 原生连接在写入后等待单次回执时使用 [Tokio 的固定轮询顺序](https://docs.rs/tokio/1.54.2/tokio/macro.select.html#fairness)。先取已就绪的回执，再处理取消或关闭。只有通过[当前回合响应核验](../../implemented/architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md#原生回合回执)才确认写入。等待循环以外的读取和权限核验各自独立。延长超时无法解决两个信号已经就绪时的选择问题。若连接结束时尚无回执，仍保留未知结果，迟到帧不能重新发起操作。

Windows 的 `a_received_write_reply_survives_immediate_private_eof` 在修正前收到原生成功回执后仍返回未知。修正后连续 16 次同时覆盖完整响应后关闭、直接关闭两条路径。后者必须保持未知。另由 `private_unknown_write_is_never_replayed_and_late_reply_is_isolated` 覆盖超时后的单次派发和迟到回执隔离。

## 原版侧边栏和归档

Tauri 的分类与归档命令共用已接入线程和持久回执。原版命令能到达 Rust 会话层，私有路由曾在第一次读取项目列表时拒绝请求。将所有方法直接交给原 App 可以省去同步名单的工作，却会把项目编辑、账号和任意元数据操作带入同一条连接。

只读连接按固定的 100 项分页请求 `project/list` 和 `threadSection/list`，游标必须为空值或有效的有界字符串。写入还需执行权限、非空规范线程 UUID 和对应方法的精确载荷。[分类](../../implemented/feature/2026-12-24-rust-gateway-codex-organization.md)只能提交项目归属或分区归属。项目清除使用空串，分区清除使用显式空值。目录增删、Git 信息、额外排序字段和目标模式写入都留在授权范围外。[归档和恢复](../../implemented/feature/2026-12-24-rust-gateway-codex-archive.md)仅传入线程标识，用户确认的停止和任务盘点在会话层完成。回执按[当前协议](../../implemented/simplification/2026-12-28-current-ai-protocols.md#会话写入回执)核对。

## 已有验证及缺口

Windows x64 的官方 App 专项先核对[登记包及内置程序](../../implemented/architecture/2026-12-31-windows-registered-desktop-images.md)。独立副本使用随包 CLI `0.180.0-alpha.5.1`、临时资料、合成 API 身份和回环模型。测试进程将 HKCU 重定向至独立键，登记一次，核对值和类型后将该路径传给两次启动的 App。首次经 Tauri 命令新建并重复同一 UUID，接入后发送和停止，断开重接后取消同一原生审批并拒绝重复响应。两次均使用[正常退出菜单](../../implemented/architecture/2026-12-21-rust-windows-codex-normal-quit-uia.md)，核对 App、utility、适配器及内置 CLI 的原代次退出和凭据文件原字节。

普通重启期间，旧记录会在新 writer 就绪前短暂存在。测试只等待已经核验退出的原记录发生变化，再执行完整的端点发现。三轮均观察到首轮正常退出残留 active，新适配器自行核验并替换。第二次从两个独立连接读到原线程后，原版账号页解除接管。原登记、观察连接和 active 记录均已撤销，原进程链仍可核验，随后才经菜单退出。每次启动前重新准备会提前清除失效记录，漏掉此路径。用户 Explorer 的环境传播和在用安装升级另行验收。

两次较早的第二笔发送失败时，隔离 App 的 utility 日志都记录 stdio 进程退出码 `0xC0000005`。Hosted 也会转交子进程退出码，单凭该值无法定位先退出的进程。失败时未收到有效回执，写入保持未知。后续独立观察 PID 的复验没有再次捕获该退出码。只在隔离测试中记录模型调用数、连接、进程链与端点状态，生产会话不输出 RPC 诊断。

该 App 内置 CLI 在读取配置时直接拒绝旧的 `untrusted` 审批策略。所有原生测试使用 `on-request` 和只读沙箱。回环模型在 `exec_command` 参数中显式申请本次审批，验证两端竞争、取消及后续拒绝，探针文件必须始终不存在。文件变更另验重接时的原生条目和差异。正式版 CLI `0.180.0` 和 App 自带 CLI 分别实测，产品版本只记录环境。

Windows x64 的 2.2.4 候选 ZIP、安装器与更新元数据摘要均已核对。解包后的 Hosted 组件通过身份与当前协议检查，并作为实际适配器运行两项原生专项。隔离 App 与 Codex CLI 0.180.0 验证了默认模型创建、[双执行者的模型选择与空聊天归属](../../implemented/feature/2026-12-20-rust-tauri-codex-session-create.md)、[账号只读预检与空闲盘点](../../implemented/feature/2026-12-22-rust-tauri-account-switch-preflight.md)、发送、停止、双端审批、断开和解除接入。候选桌面两次启动均识别原版控件、禁用 Gateway 操作、无监听并正常退出。隔离 NSIS 验证安装、注册、升级、重复拒绝、恢复、回滚、卸载和用户文件保留。实际产品签名、用户原位升级和官方 App 登录仍待验收。证据位于 `.tmp/hosted-approval/` 下的 `native-packaged.log`、`smoke-final.log`、`installer-final.log` 和 `preview-final.log`。

冷启动、旧代记录和执行器 EOF 的当前验证位于 `.tmp/harness-rc2/`，正常退出确认与原版界面的回归另见 `.tmp/hosted-normal-quit-r49/`。原版只读账号页另外签发初始化能力，前端拒绝目录、程序、端点及额外授权字段；默认本机开关在无 Gateway 状态下进入原版确认。Chromium 与 WebKit 在 1280、760 宽度的四项专项均通过，覆盖取消不写入、首次开关与初始化按钮。生产 `CodexDesktopApplication` 从所选 App 的 `resources/codex.exe` 定位原生程序，固定映像句柄阻止替换；SQLite 启动回执按资料对象与程序意图绑定 UUID，未知状态加入账号及资料变更的未决检查。共享存储查询保持平台无关，Windows 启动器不在 Linux CLI 开放。

当前官方 Codex CLI `0.180.0` 与生产普通启动器的隔离专项通过同一 writer、重复 UUID 和现成连接复用、默认客户端停用、App 存活及正常 EOF 回收；故意不公布原生连接的 App 验证超时后旧、新 UUID 都不重放，并在完整退出证据之后结束旧回执、要求新的确认。夹具使用测试进程独有的 HKCU 映射，真实用户环境不被替换，原生配置和认证字节保持不变。测试 App 补齐合成 VERSIONINFO 后才通过既有安装核验，没有放宽生产程序校验。未接入 App 的二次确认与正常退出接线另有独立验证入口；官方 App 的菜单和审批由下述独立副本专项覆盖。

Windows 当前官方 Codex `0.180.0` 的生产候选 EXE 隔离专项已通过：测试 App utility 直接启动候选，Bridge 经受核验的私有端点读取 App 创建的同一线程，确认原生 PID、home、provider、cwd；私有断开后 App 仍能读取，再次接入不更换 writer，App EOF 后候选零码退出且原生子进程已回收。用例明确拒绝私有 `thread/resume`。这是实际 Rust EXE 与实际原生 CLI 的证据，测试 App utility 不是官方原 App 的界面验收。日志为 `.tmp/hosted-stdio-r42/candidate-native-exe.log`。

共同控制回归覆盖错误令牌、旧协议、原生通知、客户端编号、审批竞争、连接前已有审批、重新初始化撤权、未知结果与迟到响应隔离。Windows 私有资料回归覆盖目录 pin、DACL、硬链接、记录大小、替换前值和并发 writer。Debian 的共同回归、当前官方 CLI 同 stdio 专项及严格 Clippy 已通过，Windows 专属启动器和私有端点不在 Linux 开放。最终汇总以同目录当前日志为准，不将忽略用例或测试 helper 空入口计入原生验收。

Tauri 的 Hosted owner、默认账号只读列表及模型详情、身份与资料诊断已接入经核验的原 App writer。会话模型和 Skill 目录按本机索引来源读取。当前原生专项验证自定义 API 不读取 ChatGPT 额度、被动读取不建立 live thread、不修改配置、App EOF 后读取失效，以及同 writer 的发送、重复 UUID 去重、精确 turn 停止、独立断开和重新接入。测试 App 和官方 App 副本分别验证双端竞争和真实菜单。ChatGPT 登录及真实额度、用户普通启动和签名升级仍待验收。

[原生审批](../../implemented/architecture/2026-12-17-rust-codex-live-approval-responses.md)在路由器、重连快照及 Tauri 私有连接按同一线程和回合失效。若只在桌面卡片消费请求，旧连接结束后路由器仍能把它交给新连接。仅凭编号消费又会让其他线程的解决通知撤销本线程的待办。按原生线程和类型化编号处理解决通知，按原生回合处理结束，关闭、回退与卸载只清理对应线程的审批。App 独有的其他请求不进入 Bridge 审批快照。

重连发生在 `item/started` 之后时，当前原生进程可能还没有持久化文件条目。路由只允许执行连接为唯一匹配的实时请求读取 `thread/items/read`。原生返回空列表时，路由以该请求保存的文件投影补齐私有回复。再次修改差异后，原 App 仍可处理原生请求，旧卡片、迟到读取和再次接入均失去对旧差异的授权。变更内容仅存在于当前进程内存。

Windows 原生专项 `tauri_commands_attach_the_app_writer_without_consuming_native_resume_receipts` 使用隔离 App、实际 Rust 适配器和 Codex CLI `0.180.0`。回环模型返回当前 `exec_command`，命令由原生 CLI 发起审批。两端看到相同类型与值的请求编号。Bridge 先回应时，超出本次选项的 `decline` 被拒，随后允许 `cancel`。另一次由 App 先取消。两次均检查审批清空、命令未创建文件、重复回应失败、原生回合结束和后续原 App 读取。初次使用 `shell_command` 的模型夹具只收到工具不支持，未产生审批。原生 CLI 的选项列表决定可用操作，产品版本仅记录本次环境。原版审批卡片及初始化确认另在 Chromium 与 WebKit 验证。

Windows 默认回归覆盖 Codex、生产启动器错误父进程、Tauri 消费者与平台，内嵌 subprocess 汇总不重复累加。Debian CLI、交互设置、Codex、领域层和平台共 265 项通过、3 项忽略。普通启动和解除专项及共同回归的当前日志统一位于 `.tmp/hosted-launch-r46/`，显式原生专项单独记录，不计入默认回归。测试 App 的协调等待覆盖多组只读查询和后续写入，时限为 120 秒；原生 RPC 时限保持不变。

普通启动组件的实际 EXE 专项验证默认 home 分派和辅助 CLI 透传；新增解除专项验证持久禁用、既有连接与 active 记录在有界时间内撤销、原 App 继续读取同一 writer，以及正常 EOF 回收子进程。Tauri 专项改为从私有摘要目录启动生产组件，并通过原版 `accounts` 的 `releaseDesktopRuntime` 验证相同撤权、原生文件与外部环境保留。直接开发启动组件没有可恢复的普通启动归属，不向账号页签发解除能力。外部环境值无法读取时仍允许持久撤权，禁止由显示失败恢复接管。

原版账号 UI 只为 `localDesktop` 且 `canManage` 的默认运行时放行分别签发的初始化和解除能力。初始化必须包含当前 UUID、两项确认和精确字段；不放行账号修改、独立档案、远端路径、端点或网页提供的程序。桌面默认开关由本机能力进入原版确认，不以虚构 Gateway 运行状态放行。用户级登记锁保留生产的并发拒绝，独立合成夹具在测试内部串行，不通过放宽产品锁时限消除竞争。

`.tmp/hosted-launch-r46/` 的最终 release 已成功结束；使用现有浏览器缓存复跑的 Chromium/WebKit 宽窄窗口共 8 项通过。组件和发行验证记录在 `.tmp/hosted-package-r47/`：3 项组件资源核验、2 项安装树核验、7 项 Node 包合同回归通过；真实 ZIP 解包后的 EXE 再通过同版本和当前协议查询。隔离预览安装验证 v7 八文件载荷、旧 v5/v6 六文件载荷、崩溃恢复、幂等及回滚；原生 NSIS 以随机产品登记验证安装、升级、重复拒绝、回滚、恢复、卸载及无关文件保留。NSIS 的首次专项发现卸载遗漏新增组件，修正精确删除清单及两条资源分支的链接检查后复验通过。安装包是未签名候选，以上专项没有登记真实 Codex 启动环境或替换用户安装。

当前源码的 Windows `bridge-desktop` 与 `bridge-codex-hosted` release 构建成功；Tauri 命令专项复制该 release 适配器后通过，覆盖原版账号模型详情与模型条目、配置及认证文件未改、后续发送停止和 EOF 撤权。Debian 当前官方 CLI 同 stdio 专项独立通过。结果、组件摘要和共享输入核对记录在 `.tmp/hosted-settings-r44/`。这些证据不构成 release 桌面界面、签名或安装升级验收。可复查的开发组件归档 `.tmp/hosted-stdio-r42/bridge-codex-hosted-windows-x64.zip` 保存该次 18 项输入摘要及同字节 EXE 的原生验证，不代表当前改动已经打包交付。Hosted 私有传输只在 Windows 生产路径编译，Linux 的相同控制协议只进入测试程序，不增加 Linux CLI 的管理 IPC。

## Related decision audit

- [共享原生运行时](2026-11-08-codex-shared-desktop-runtime.md)部分重叠：同 writer、初始化和原 App 生命周期理由继续适用，侧边标签同步结论保持原范围。
- [保持原生启动链的旁路接入](2026-11-29-codex-unmodified-native-attachment.md)部分重叠：本方案替换已存在的 Hosted stdio 适配器，不声称满足该篇更严格的无启动器旁路目标，也不把早期 Unix listener 实验扩大为当前 App 证明。
- [整体 Rust 迁移](2026-12-16-rust-tauri-gateway.md)与[当前账号协议](../../implemented/architecture/2026-12-30-current-codex-account-runtime.md)继续约束交付范围、账号身份和写入门禁。本篇承接 Hosted Desktop，不能恢复已经移除的凭据导出接口。
- [运行链审计](../../implemented/process/2026-12-19-python-runtime-residual-audit.md)继续记录旧入口；只有真实 Rust 启动、连接、执行和回收均通过，才从其剩余项中移除本路径。没有被完整吸收或需要归档的既有决定。

## Alternatives considered

直接让 Rust 连接另一个已经验证的 daemon，可复用现有 transport 和 owner 核验，但该 daemon 不是当前 App 的 stdio writer，不能解决同进程权限或审批归属。

将 App 改为显式 Unix/WebSocket listener 可利用原生多连接，但连接来源可能改变本地系统验证、App 工具和执行器能力，现有隔离证据不足以证明等价。因此先保持现有 stdio 原生参数与初始化。

保留 Python Host 可沿用既有行为和验证，短期风险较小，却使 Rust 发行继续依赖冻结 Gateway，不能完成本次整体迁移。只移植字节代理而继续调用 Python 会话控制器，同样不满足退出条件。

从 PATH 或本机开发目录动态寻找 Hosted 程序能简化开发预览，但无法证明交付组件与桌面宿主同版本，也使普通启动依赖外部文件。随包固定资源增加两个载荷及安装、恢复、卸载清单维护成本，换取可逐项核验的版本与来源；缺少组件时保持拒绝，不搜索替代程序。

## Acceptance criteria

- 当前协议的 App 与 Bridge 请求编号独立，数字与字符串编号保持类型，通知不丢失，私有响应不泄漏，旧协议不能取得 Bridge 控制权。
- 原生进程、home、owner、provider、cwd、当前任务和审批来源均有独立证明；错误用户、进程、代次、目录及伪造端点拒绝连接。
- 原生审批单次消费，关闭和超时不重放，断开控制连接不结束 App，App 正常退出回收其原生子进程。
- Windows 当前原生 CLI 隔离用例和真实原 App 的原版界面验证发送、停止、审批、登录范围与再次接入；Linux CLI 入口和 Tauri 无 Gateway 边界不回退。
- 打包产物包含所需 Rust 组件且无 Python/Electron 回调，新旧安装、故障恢复及权限资料边界另有实际证据。只完成路由或合成测试不能标为 implemented。

## Risks

透明路由位于原 App 的输入输出路径，阻塞、编号碰撞或错误关闭会影响当前任务。Windows 管道与进程 ACL、安装路径变化、辅助 CLI 分流和源版本差异必须按现有边界处理。真实账号、正式签名和已有用户安装升级仍需专门验收。
