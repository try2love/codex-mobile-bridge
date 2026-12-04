# Agent Note: 仓库固定版本的团队 Agent Skills

Status: implemented

## Problem

开发者各自依赖本机安装的 Agent Skill 时，规则和参考资料会随个人安装状态及更新时间漂移。同一个仓库任务因此可能使用不同的决策记录流程或界面评审标准。

## Decision

团队共享的 Agent Skill 固定在 `.agents/skills/` 并提交到仓库。`.agents/skills/README.md` 记录用途和上游提交；升级通过明确审阅的仓库变更推进，不随开发者本机的全局安装自动变化。根 `AGENTS.md` 与 `CONTRIBUTING.md` 指向适用 Skill，Write Notes 用于非平凡工程决策，Apple Design 用于相关界面设计和评审。

`npm run verify-notes` 使用仓库内 Write Notes 脚本检查笔记目录、格式和归档封印。独立的 GitHub Actions 工作流在 PR 与 `main` 推送时运行该命令，归档校验读取本次变化前的基线。PR 模板要求说明适用的项目 Skill，并为非平凡决定链接笔记。

## 当场审计

按“项目级 Skill、团队 Skill、Agent 开发规范、笔记校验”检索活跃的 `process`、`architecture`、`proposed` 与 `rejected` 笔记。现有 PR 范围校验和维护范围笔记分别规定产品测试选择与代码维护范围，不涉及共享 Skill 分发；归档笔记保持不变。

## Alternatives considered

- 让每位开发者从个人 Skill 目录安装，可以独立升级，但团队无法固定共同的规则与参考资料版本。
- 使用 Git 子模块可以保留 Skill 独立仓库历史，但需要开发者额外初始化子模块，容易使首次检出缺少 Skill 内容。
- 将完整 Skill 内容提交在项目中，使检出即可使用并让升级出现在可审阅的差异里；代价是仓库承担同步上游的维护工作，因此采用此方式并记录来源提交。

## Testing

`npm run verify-notes` 通过：329 篇笔记的目录、相对链接和格式检查通过，归档封印检查通过（当前无归档笔记）。Ruby YAML 解析确认工作流包含 `verify` 任务并运行该命令；`git diff --check` 通过。Skill 按记录的上游提交安装，Apple Design 副本保留上游 MIT 许可证。

## Consequences

所有检出仓库的开发者获得相同 Skill 内容和参考文件，PR 可以审阅规则的更新，笔记校验失败会阻止工作流通过。代价是仓库增加约 1.7 MB 的参考资料，并由维护者负责审阅、固定和更新上游副本。
