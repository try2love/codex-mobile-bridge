# Agent Note: Codex 下一条消息预测

Status: implemented

## Problem

手机输入区缺少原版 Codex 的下一条消息建议。软键盘可能只触发输入事件，中文输入法也会用空格选词。

## Decision

只对已连接的本机桌面会话开放。跟随原版的 thread/sample 调用，按会话和最后完成的轮次复用 composer_predictions 中的建议。聚焦空输入框后仍没有记录才使用固定提示词采样，按轮次去重。页面只能指定来源轮次和是否允许采样，不能指定提示词、模型或工具。灰字作为占位符，空格接受后走原有草稿路径。

## Alternatives considered

本机 Codex CLI 0.180.0-alpha.5.1 的 thread/prediction/request 实测返回 -32601。普通对话发送会产生新轮次，无法保证草稿语义。

## Consequences

补充采样可能消耗当前模型额度。结果只在原生适配器内存中保留，最多 128 条。采样失败或原版没有给出建议时保留原占位符。桌面连接需要重新初始化才能载入新版适配器。浏览器模拟覆盖了软键盘事件，iPhone 真机体验仍需验证。
