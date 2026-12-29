# Agent Note: Codex 下一条消息预测

Status: implemented

## Problem

手机输入区缺少原版 Codex 的下一条消息建议。软键盘可能只触发输入事件，中文输入法也会用空格选词。

## Decision

各接入共用[空草稿检查](2026-12-28-suggestion-draft-boundary.md)，输入后隐藏建议，保留原生来源与键盘约束。

原生自动预测只对已连接的本机 Codex 桌面会话开放。观察原版的 `thread/sample` 调用，按会话和最后完成的轮次复用 `composer_predictions` 中的建议。灰字作为占位符，按空格或 Tab 接受后走原有草稿路径。没有可采用的建议时，Tab 正常切换焦点。组合键、输入法选词、粘贴和已有草稿保留原来的输入行为。额外采样遵循[输入建议的单次授权](2026-12-27-composer-suggestion-consent.md)，模型和提示词的选择见[输入建议设置](2026-12-28-composer-suggestion-settings.md)。

旧版共享中继的服务端和电脑连接器都按动作校验请求。缓存查询和手动采样共用会话级 POST `prediction`，两个端点都要更新。GET 仍被拒绝。局域网和普通反向代理不经过这层校验。

## Alternatives considered

本机 Codex CLI 0.180.0-alpha.5.1 的 thread/prediction/request 实测返回 -32601。普通对话发送会产生新轮次，无法保证草稿语义。

## Consequences

采样失败或原版没有给出建议时保留原占位符。已有连接按原协议继续工作，载入新版适配器并重新握手后才有建议。浏览器模拟覆盖了软键盘事件，iPhone 真机体验仍需验证。
