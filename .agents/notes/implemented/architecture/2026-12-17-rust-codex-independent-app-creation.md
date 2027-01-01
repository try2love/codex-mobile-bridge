# Agent Note: Rust Gateway 本机 Codex App 新建会话与项目关联

Status: implemented

## Problem

独立聊天、已信任的 App 项目与本机 CLI 项目使用不同的工作目录和来源。复用同一个不带来源判断的项目键会混淆配置和信任边界。首次创建结果丢失后，重复 `thread/start` 可能产生两个聊天。

## Decision

Linux CLI 网关的 `POST /api/sessions` 接受 `id`、`project`、`title`、可选 `kind` 及[显式模型选择](../feature/2026-11-04-shared-creation-model-selection.md)。省略类型时使用 `desktop`。App 独立项目键为 `local|independent`，其余 App 项目要求已登记且受信。`cli` 只接受[本机 CLI 项目](../feature/2026-10-14-cli-session-creation.md)，来自原生 CLI 历史或单独登记的已有目录。项目和模型选择仅开放给回环管理入口。标题保留空值语义，拒绝控制字符及超过 120 字的输入。

网关为独立请求在资料目录下创建并校验 `independent-chats/<request-id>` 隔离目录，客户端不能指定或覆盖 cwd。已登记项目则只使用服务端从 Codex app-server `project/list` 重新解析的精确 project ID、规范根目录与文件系统对象身份；`config/read` 未确认 `trust_level=trusted` 的项目不进入桌面列表。项目 key 摘要绑定 app-server ID、规范路径和稳定目录身份；创建前再次解析并复核身份。Codex 的 `.codex-global-state.sqlite` 项目 ID 与 app-server `project/list` ID 属于不同机制，本路径从不把前者当成 `thread/start.projectId`。

本机 CLI 或明确选择模型时，网关连接已运行且身份可核验的原生服务。选择绑定同一项目及目录版本，写入前用当前目录复核，在 `thread/start` 回执核对模型、强度、工作目录与接入，完成前核对索引中的来源和 provider。模型回执不明时保持未确认，禁止靠空历史补证。App 沿用默认模型时，运行时由已选择的本机 `LocalRuntime` 提供，使用短命 `app-server --listen stdio://` 客户端；initialize 使用既有 `codex_mobile_bridge` clientInfo 名称，使 Codex 索引继续把线程归为桌面来源；初始化后核对 `server/diagnostics` 的 `process.id` 与当前 stdio 子进程一致。创建请求只发送 `thread/start`，不发送 `turn/start`。项目创建先用当前运行时的 `generate-json-schema` 核验 `ThreadStartParams.projectId` 与 `ProjectListResponse.data`，不支持即在创建前停止。创建成功必须在 `thread/start` 返回值和后续 `thread/read` 中核对相同 `projectId`、目录对象身份、cwd、线程 ID、标题和空 turns。

运行时和意图摘要绑定到 `bridge_storage::Journal` 的持久创建回执：拿到线程 UUID 后立即记录，`Unknown` 永不释放或重放，已创建但未完成的请求重试只执行 `thread/read` 核验，不重发标题或 section 写入。独立创建沿用标题 `thread/name/set` 或保留 section 的 `thread/section/move`，后者沿用[无名称原生聊天持久化决定](../bug-fix/2026-11-12-optional-codex-chat-name.md)。项目目录在创建前、短命 app-server 启动完成后且首个 `thread/start` 发送前、原生创建后和元数据写之前复核身份；启动期间目录改变时关闭连接，并且只在确认创建请求尚未发送时释放 pending 回执。因 app-server 接收 cwd 字符串而非目录句柄，路径复核缩小替换窗口但不声称消除所有并发文件系统竞态。关闭 stdin 并等待进程退出后才标记完成。完成后网关通过系统 URI handler 尝试打开 `codex://threads/<id>` 并返回 `opened`，不能启动 App 时仍保留已完成会话、向网页显示回退提示并由工作台打开会话。

`GET /api/projects` 在 loopback 上合并 Gateway 私有项目登记与 Codex App 已信任的原生项目；LAN listener 只返回空列表和 `canBrowse:false`，不枚举或泄露本机路径。通过 Bridge 登记的目录保留其稳定 key，并用 `nativeProject` 表示 Codex App 是否也在 app-server `project/list` 中登记。`POST /api/projects/browse` 仅浏览本机直接子目录，`POST /api/projects` 只登记已存在目录；目录新建须经携带父目录身份的 Picker，未绑定父身份的 `createDirectory:true` 登记请求拒绝。浏览返回 opaque identity 字符串，仍接受旧 `{cwd,device,inode}` token（超出 JavaScript 安全整数范围的 legacy identity 会拒绝）。`POST /api/projects/trust` 对 Bridge 登记 key 使用两阶段显式确认，只写唯一启用的 user config layer 中精确项目键，使用 `expectedVersion`，回读后才报告受信任；旧原生 key 仍只读核验。原生 key 使用短摘要并将 UUID 型 key 的信任和创建作为回归。信任不伪造原生项目登记；会话创建按登记 key 重读身份和信任，并要求唯一精确根目录的原生 ID。目录发现或 helper 失败时仍保留独立聊天创建与警告。其他入口和能力返回明确的未实现错误，而不是回退旧运行时。

## Wire and state invariants

- Host/origin、登录和 CSRF 仍由现有 Gateway guard 执行；请求体和查询参数均使用 `deny_unknown_fields`。
- `Journal` 的 `pending → created → complete` 状态绑定 request、意图和 runtime 摘要；已完成请求直接复用线程 ID。
- 本机项目列表和路径核验绑定到 loopback listener，而不信任 Origin、请求头或转发地址；LAN 项目创建在访问文件系统或启动 Codex 前拒绝。
- 原生项目 key 绑定 app-server ID、规范根路径和平台目录对象身份；Gateway 项目 key 绑定路径与对象身份，并在创建时唯一映射到原生项目 ID。路径替换、信任变化或原生项目歧义不会继续使用过期选择。
- Codex 全局状态中的项目记录和 app-server project ID 不互相转换；信任写入使用 app-server `config/batchWrite` 的单键 `expectedVersion` 更新并回读，信任状态不代替 `project/list` 原生登记。
- `thread/start` 未发送时才可释放 pending；发送结果未知、元数据写入未知或回读不一致均保持待核验并返回冲突，不自动重试。
- 独立 cwd 必须位于当前 Gateway 资料目录，目录和目标拒绝符号链接；Unix 目录权限设为 0700。
- Gateway 以容量 1 的非等待 Semaphore 限制短命创建进程；忙碌时立即拒绝，不积累无界启动队列。已完成收据在取得容量前直接复用。
- `codex_mobile_bridge` 来源标识沿用 [客户端来源与能力边界](2026-12-09-client-provenance-and-capabilities.md) 中已映射的桌面来源；本地 App 打开只使用由服务端 UUID 构造的 deep link，不接受客户端 URL。

## Alternatives considered

继续调用旧 Python 创建器可以立即复用所有项目和模型行为，但会保留 Python 运行时依赖及跨层注入，违反迁移边界。直接把 Codex 全局状态里的项目 ID 当作 app-server `projectId` 会绕过两套来源各自的语义，故项目关联只用 `project/list` 返回的运行时 ID。直接连接长期运行的 Codex daemon 可以减少启动开销，但会扩大 owner 交接和未知写入范围；本阶段选择短命 stdio 客户端，关闭后再由桌面接管。依靠 Origin、请求头或代理地址判断“本机调用”无法形成文件系统安全边界，故每个监听器从绑定地址确定权限；LAN 监听不返回项目路径。由客户端自行构造 `codex://` URL 可以少一个平台函数，但会扩大可被操纵的系统打开边界；因此 URL 由可信 UUID 在 Gateway 内部构造，并只报告系统 handler 是否接受。允许客户端提交任意 cwd、在线修改信任配置或把目录浏览先返回给网页可以更快开放创建，但会绕过明确确认、原生登记与目录身份核验，因此本阶段只显示已信任的原生项目。

## Consequences

本阶段可在没有 Python 的 Rust Gateway 中验证本机目录浏览与持久登记、配置层版本化的明确目录信任、已登记且已信任项目的原生 ID 关联、独立空聊天、项目 ID 与目录身份绑定、幂等重试、Codex 桌面来源、标题/section 物化、native deep link 尝试和未知结果隔离。LAN 客户端仍可创建独立空聊天，但看不到本机路径；Codex 项目列表失败时网页保留独立创建和目录浏览并显示警告。代价是暂时不支持远程 CLI 项目查询、SSH/WSL 创建及其他 Agent；经 Gateway 信任配置的目录若还未出现在原生 `project/list`，必须由用户先在 Codex App 登记。相关选择与信任细节见[本机项目选择和信任写入](2026-12-17-rust-local-project-selection-and-trust.md)。上述限制仍属于总迁移提案，不能由兼容字段推断已完成。app-server 只接受路径字符串，目录身份复核不提供句柄级消除竞态的保证。

## Testing

`rust/gateway/src/api.rs` 与 `rust/platform/src/codex_runtime.rs` 覆盖 fake `CreationFactory`/stdio 会话、项目分页与重复游标、目录浏览/登记、旧 Picker identity、双阶段信任、精确配置层写入、未知写不重放、目录替换、native project ID 唯一映射、schema 门控、LAN 拒绝、严格请求字段、独立目录、标题/section、重复 request ID、`Created incomplete` 只读恢复、未知结果隔离、并发限流和 native open 报告。stdio 子进程夹具验证 initialize 来源名、Codex Home、响应、超时隔离与 EOF 退出。完整 Codex 进程、真实桌面接管和跨平台验收尚未由这些夹具替代。

相关决策：[Rust + Tauri 总迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)、[本机项目选择和信任写入](2026-12-17-rust-local-project-selection-and-trust.md)、[Codex 项目身份与信任流程](../feature/2026-10-29-codex-project-trust.md)、[原生 Codex 写入与未知结果保护](2026-12-16-rust-codex-explicit-resume-and-text-send.md)。已存在本机 Tauri 线程的显式重命名使用独立 live owner/Journal 契约，见[Tauri 本机 Codex 显式重命名](../feature/2026-12-20-rust-tauri-codex-session-rename.md)。
