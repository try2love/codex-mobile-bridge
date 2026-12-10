# Agent Note: 始终标明会话来源

Status: implemented

项目模式采用[独立列表阅读设置与项目文件夹呈现](../feature/2026-11-29-independent-list-reading-and-project-folders.md)的明确例外；本篇来源规则在最近模式继续有效。

## 问题

仅包含 CLI 聊天的列表看起来像 Desktop 聊天，因为只有一种来源可用时来源标签会消失。用户无法判断将由哪个运行时继续聊天。

## 决策

每个会话行都在日期上方显示来源：Codex APP/CLI/IDE、Claude Code/Cowork/CLI、DeepSeek Harness APP。未知来源使用既有本地化的“其他来源”标签。来源选择器仍仅在存在多种可用类型时显示；它的可见性与行内身份标识独立。

本决定只替代[统一 Claude 聊天列表](../feature/2026-10-14-claude-unified-chat-list.md)中单一类型不显示行标签的规则。时间顺序、过滤、选择与项目分组仍遵循该笔记。

阅读间距联动和分组内重复位置的省略见[聊天列表阅读间距](../feature/2026-11-29-chat-list-reading-density.md)；任何密度仍保留本篇规定的来源标签。

## 备选方案

只在混合列表中显示标签能节省少量视觉空间，但单一来源用户无法识别运行时。要求每个列表都显示选择器，则会在没有过滤选项时增加控件。

## 影响与验证

所有来源使用现有双列行布局和滑动稳定性规则。DOM 回归覆盖单一来源的 Codex/Claude/DSH、旧 Desktop 行和未知来源。不存在过滤选项时，来源选择器仍隐藏。
