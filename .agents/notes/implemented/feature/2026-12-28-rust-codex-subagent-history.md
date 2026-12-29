# Agent Note: Rust 读取已保存的 Codex 子智能体

Status: implemented

## Problem

原版工作台用父聊天和子线程编号查看已保存的任务。普通历史索引刻意排除子线程，单独用子线程编号读历史会绕过父聊天的访问范围。相同编号还可能出现在本机和受管主机各自的资料目录中。旧面板将“子智能体”与“侧边聊天”共用一个开关，导致只读工作台也需要开通创建能力。

## Decision

Codex 索引在一次只读事务中确认父聊天属于可浏览的 Desktop、CLI 或 IDE。只识别原生存档中的 `subagent.thread_spawn.parent_thread_id`。树按层和更新时间取最多 128 项，包含归档子任务。每次展开从指定子线程向上逐级核验，最多 32 层，遇到循环、断链或错根即拒绝。详情使用[历史记录](../architecture/2026-12-17-rust-codex-rollout-history-pages.md)的目录与文件头身份检查，从末尾 8 MiB 提取最近十轮。时间遵守[消息时间](2026-11-09-native-message-time.md)约束。状态只说明写入记录时的情况。

Linux CLI 在已登录的 `GET /api/sessions/{id}/subagents` 提供树，参数 `id` 选择详情。原版工作区用 `canReadSubagents` 单独控制面板。Tauri 通过 `codexSubagents` 读取当前或已登记的本机实例，远端请求只接受受管主机标识。读取前后核对目标。远端助手在目标机完成查询，响应绑定原父线程和指定的子线程。主机失效或传输失败时结束读取。所有入口只投影文本和任务描述，不提供图片、工作区、恢复或派发能力。

## 当场审计

[CLI 历史](2026-10-14-codex-cli-access.md)继续排除内部子线程。[原生删除](2026-11-07-native-session-deletion.md)和 [Rust 删除](2026-12-24-rust-gateway-codex-delete.md)各自约束确认范围。只读树有数量上限，不能作为完整的删除清单。[现有任务面板](2026-11-01-native-context-and-background-controls.md)仍由各客户端提供各自的可取消任务。[受管助手](../architecture/2026-12-21-tauri-managed-ssh-helper.md)与 [WSL 只读路由](../architecture/2026-12-18-rust-wsl-readonly-helper-routing.md)继续约束主机选择。保留[迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)。活跃笔记中未发现可整体替代的决定。

## Alternatives considered

让普通历史接口直接接受子线程编号可以复用现成分页，却无法证明调用方能读取所属的父聊天。在本机缓存远端任务树能省去一次连接，但登记变化后旧缓存不能证明当前归属。将面板权限与侧边聊天一起开启会同时暴露创建入口。

## Consequences

用户可以在历史模式下查看任务明细。每次打开详情多一次对祖先链的核验。[当前助手协议](../architecture/2026-12-21-tauri-managed-ssh-helper.md)为 v13，受管主机需使用随包的同版助手。普通 Codex 列表不增加子线程。

## Verification

Windows x64 与 WSL Debian 的合成索引测试覆盖归档、错根、循环、外部路径、文件头错配、数量和回合上限。Windows 通过 Tauri 命令测试读取选定目录。Linux CLI 的 `node scripts/smoke-rust-web.cjs --packaged` 用隔离 SSH 传输运行实际助手，同号本机与远端子任务返回各自的回复。Chromium 和 WebKit 分别在 1280 和 390 像素视口打开原版面板，核对任务状态和回复，侧边聊天与发送保持禁用。
