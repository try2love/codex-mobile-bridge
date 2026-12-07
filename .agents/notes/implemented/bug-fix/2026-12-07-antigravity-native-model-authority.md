# Agent Note: Antigravity 原生模型兼容与配置权威

Status: implemented

## Problem

PR311 将没有匹配普通模型的原生 Orchestrator 当作失效模型。旧目录没有 groupedModels 或基础模型改名时，合法原生 ID 被隐藏。

## Decision

启用且原生 ID 合法的条目保持可用，目录分组缺失不是失效证据。仅原生 disabled 或 deprecatedModelReplacements 的旧、新枚举与当前目录精确匹配时移除旧条目；缺字段、矛盾映射和未知结构保留旧路径。

与[原双层适配记录](2026-12-06-antigravity-238-orchestrator-backend.md)部分重叠：后台轻量读取和可选数据库列仍保留；本记录取代依靠基础模型缺席过滤条目的决定。

## Alternatives considered

保留原过滤能移除新版目录残留的旧条目，但无法区分真正下线和合法独立模型。按模型名字列黑名单不能处理改名或旧客户端，因此不采用。

## Consequences

缺乏明确停用证据时可能继续展示原生目录声明可用的旧条目，由原生服务确认可用性，桥接不擅自更换用户已选模型。测试覆盖旧平铺、缺少基础模型、重命名和矛盾替换映射。
