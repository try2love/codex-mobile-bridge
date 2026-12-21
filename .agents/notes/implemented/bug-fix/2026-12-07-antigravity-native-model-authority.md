# Agent Note: Antigravity 原生模型兼容与配置权威

Status: implemented

## Problem

PR311 将没有匹配普通模型的原生 Orchestrator 当作失效模型。旧目录没有 groupedModels 或基础模型改名时，合法原生 ID 被隐藏。

## Decision

未手动指定模型时，详情和目录按已对齐的原生回答反向查找最后一个能被当前目录验证的主模型，忽略辅助 worker。该值只用于展示和解释上下文窗口，不写入设置或成为下一轮发送参数。转录已经包含用量且模型未变时可以短时复用窗口上限。任务数量来自原生状态，模式和目标操作仍受客户端能力约束。

启用且原生 ID 合法的条目保持可用，目录分组缺失不是失效证据。仅原生 disabled 或 deprecatedModelReplacements 的旧、新枚举与当前目录精确匹配时移除旧条目；缺字段、矛盾映射和未知结构保留旧路径。

与[原双层适配记录](2026-12-06-antigravity-238-orchestrator-backend.md)部分重叠：后台轻量读取和可选数据库列仍保留；本记录取代依靠基础模型缺席过滤条目的决定。

原生目录的 ClientModelConfig 与 ModelVariantList 声明模型枚举、思考分组及 defaultThinkingSuffix；这些字段不声明任意规划模型与执行模型的合法组合。桥接保留每个原生 Orchestrator 的 ID/枚举，并仅作显示分组；普通思考变体仍映射回原生已声明枚举，默认强度可取结构化 defaultThinkingSuffix。

原补丁按 execution/offload 描述、hydrogen 名字、high 强度和 claude/opus 家族合成配置的路径移除。不提供未经确认的 orchestrator: 合成 ID，也不发送猜出的 execution_model。原生服务自行管理原生 Orchestrator 的执行器。新旧目录、显示、额度和发送复用既有同一原生索引，保持账号核验和有歧义反向映射保护。

发送和新建优先用会话显式选择。未选模型时，读取本来源的 `defaultOverrideModelConfig.modelOrAlias.model`，同一次请求的指令发现、建会话和首条消息共用该原生枚举。服务没有声明默认值时保留旧协议的省略行为；声明无效或已明确停用时，发送前要求重新选择。默认值不写入会话设置。未指定规划模型导致的原生错误只投影选模提示，不展示服务端堆栈。

## Alternatives considered

保留原过滤能移除新版目录残留的旧条目，但无法区分真正下线和合法独立模型。按模型名字列黑名单不能处理改名或旧客户端，因此不采用。

## Consequences

缺乏明确停用证据时可能继续展示原生目录声明可用的旧条目，由原生服务确认可用性，桥接不擅自更换用户已选模型。测试覆盖旧平铺、缺少基础模型、重命名和矛盾替换映射。

原生模型重命名、描述插入 execution、目录重排均不会产生额外执行权限。原始 PR 的合成组合断言改为原生映射与拒绝未确认组合的协议测试，保留其缓存复用、可选数据库列和轻量后台验收。

## Verification

桌面版独立测试目录复现了省略模型时原生接收请求后报 `plan model not specified`。显式采用当前服务的默认枚举、通过网关自动取默认值在分支续聊、直接新建均能写入专用文件。`test_antigravity_model_effort.py` 还覆盖默认值、无默认值、停用、指令与规划模型一致性；`test_antigravity_stop_generation.py` 验证选模期间停止不会发出旧请求。

`test_antigravity_model_collisions.py` 覆盖旧平铺、分组冲突、默认强度、误导描述与行顺序、矛盾和未知类型的替换元数据；未知容器类型曾触发 TypeError，增加精确字符串验证后回归通过。`test_antigravity_238_orchestrator.py` 覆盖原生 ID 的保存、显示、额度、发送和创建，以及缓存复用、旧数据库列与轻量读取。测试使用合成协议夹具，不代表旧版 AGY 实机验收。

原生枚举入口只接受非空字符串。新增替换索引使用集合，若直接接受容器或布尔值会令整个目录失败；先隔离无效条目，保持其他合法模型可读和可发送。
