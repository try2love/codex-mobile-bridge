# Agent Note: 远端 Rust helper Magpie v5 只读烟测

Status: implemented

## Problem

Windows Rust 包的远端 helper 需要在授权 SSH 主机上确认标准输入输出协议、目标
架构和 Magpie 会话发现是否仍保持只读。仅有 fixture 不能证明真实 Linux Codex
目录可被当前 helper 读取；同时不能因为目录或模型目录失败而恢复、发送或修改
真实会话。

## Decision

使用已暴露的 Xterminal SSH 主机 `10.17.24.100`，以当前 Windows 包内已摘要校验
的 v5 `bridge-remote`（SHA-256
`c45717948ce22f226a88d73832642804ddcb5f6bc4e6eb11b7c0d2afdfb8d741`）临时上传到
`/tmp`，通过版本 5 typed stdio 帧执行 `Hello`、活动/归档 `List` 和在发现 Magpie
thread 时的一次 `ModelCatalog`。helper 使用目标用户 `/root/.codex`，只读现有
索引和原生配置；不调用 resume、send、stop、approval 或任何配置写入。

临时运行所需的版本+摘要 cache 只创建 history cursor key；烟测后删除 helper、
脚本、cursor key 和空 cache 目录，并复核全部临时路径不存在。没有安装到目标用户
的长期 cache，也没有启动常驻服务。

## Alternatives considered

只运行本地协议测试无法确认真实主机上的 Codex 索引与 Magpie 来源；因此增加一次
受限 SSH 只读烟测。直接重启 Codex、重建 daemon 或凭借目录失败自动切换 provider
会改变真实运行态，违反 owner 和未知结果不重放边界，拒绝。

## Consequences

helper 报告 `linux/x86_64`、版本 `0.1.0`；活动索引读取 100 条、归档索引读取
3 条，所有返回行的 `model_provider` 均为 `magpie`。模型目录调用返回 typed
`unavailable`，没有把失败转成空模型或重试，也没有泄露 thread、cwd、模型 ID 或
凭据。该结果证明协议和 Magpie 会话发现的只读链路可达，但不证明当前 daemon
owner 允许目录读取，也不等于 Windows Tauri Gateway 登录后的端到端验收。

## Testing

- Xterminal SSH 连接状态为 connected，目标主机 `Linux x86_64`；上传后远端 SHA-256
  与包内 manifest 一致。
- Hello/List/ModelCatalog typed frame smoke 完成；输出仅保留架构、计数、provider
  聚合和 typed 结果类别。
- 远端清理复核 `cleanup=complete`；Codex/Magpie 进程、socket 和配置未被停止或
  改写。
- 本地 Rust fixture 仍覆盖 CC Switch/Magpie profile、Unicode route 和 fail-closed
  catalog；真实 CC Switch 活动 profile 尚未发现，账号切换/额度仍未迁移。
