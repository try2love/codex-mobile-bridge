# Agent Note: 合并通知扫描的状态写盘与策略读取

Status: implemented

## 问题

通知扫描每发现一条会话状态变化，就把完整的 `notification-attention.json` 或 `notification-completions.json` 写回磁盘。冷回填一轮最多读 8 条会话，因此一轮扫描可能重写 8 次大文件。暖态下每条已缓存空闲会话又会重新读取策略和 watches 文件，历史 attention 基线也在每轮扫描重新解析和检查策略。扫描耗时随历史记录数量线性增长，并出现秒级长尾。

## 决策

扫描期间把 attention 和 completions 的变更记为脏标记，每轮最多写盘一次。投递前先强制落盘，保留崩溃后不重复提醒的语义。桌面会话循环复用本轮读取的策略和 watches，`_completion_pending` 与 `_attention_pending` 接受已算好的策略并延迟写盘。没有 pending 的 attention 基线只在每分钟一次的清理轮检查目标与策略，缓存 attention key 的解析结果。扫描结束或异常退出时统一 flush。

## 备选方案

逐条立即写盘能保证每条状态更新后立刻落盘，但写盘成本随扫描条目数放大，且同一轮扫描内的多次重写互相覆盖。把状态拆成小文件可以降低单次写盘体积，但会改变现有持久化格式和升级路径。

## 后果

暖态扫描不再按会话数读取策略文件，冷回填一轮只写一次状态文件。投递路径在发送前仍会同步落盘，失败重试和重启去重行为不变。无 pending 的历史 attention 清理最多延后一分钟，待处理的 attention 记录仍每轮检查。
