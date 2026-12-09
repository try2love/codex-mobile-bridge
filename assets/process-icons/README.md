# 中间过程图标

37 个操作图标，用于 Agent 会话过程、问题与权限卡片，也可用于项目主页。所有图形为项目内维护的 SVG 路径，不依赖系统字体或 Apple SF Symbols。授权遵循仓库根目录 LICENSE。

![图标总览](catalog.svg)

## 使用

单图采用 24 × 24 viewBox、1.6 描边、圆端点与圆连接，使用 currentColor；推荐与文字垂直居中。直接内联 SVG 时继承容器颜色；通过 img 引用时不继承外层 color，可用于默认深色图标。不要通过字体字符替代图形。

页面运行时唯一源文件是 [process-icons.js](../../web/shared/process-icons.js)。修改后运行 node scripts/export-process-icons.cjs，同时提交源文件、单图和总览图；node scripts/export-process-icons.cjs --check 可检查一致性。此目录没有构建依赖，可在项目主页中直接复用。

35 号扳手使用清晰的开口与圆角握柄，已按 16、20、24、48 px 查看。25 号是子 Agent 图标家族的代表图形；聊天中的具体子 Agent 继续按稳定身份分配几何图形。

## 编号与资产

| 编号 | 操作 | SVG |
| --- | --- | --- |
| 01 | 过程汇总 | [process.svg](process.svg) |
| 02 | 思考摘要 | [reasoning.svg](reasoning.svg) |
| 03 | 计划与待办 | [plan.svg](plan.svg) |
| 04 | 当前目标 | [focus.svg](focus.svg) |
| 05 | 读取文件 | [file-read.svg](file-read.svg) |
| 06 | 浏览目录 | [directory.svg](directory.svg) |
| 07 | 查找文件 | [file-search.svg](file-search.svg) |
| 08 | 搜索代码与文本 | [text-search.svg](text-search.svg) |
| 09 | 创建文件 | [file-create.svg](file-create.svg) |
| 10 | 编辑文件 | [file-edit.svg](file-edit.svg) |
| 11 | 删除文件 | [file-delete.svg](file-delete.svg) |
| 12 | 移动或重命名 | [file-move.svg](file-move.svg) |
| 13 | 文件变更汇总 | [file-diff.svg](file-diff.svg) |
| 14 | 执行命令 | [command.svg](command.svg) |
| 15 | 向终端输入 | [terminal-input.svg](terminal-input.svg) |
| 16 | 等待任务 | [wait.svg](wait.svg) |
| 17 | 独立工具输出 | [tool-output.svg](tool-output.svg) |
| 18 | 定时任务 | [schedule.svg](schedule.svg) |
| 19 | 网页搜索 | [web-search.svg](web-search.svg) |
| 20 | 读取网页 | [web-read.svg](web-read.svg) |
| 21 | 浏览器交互 | [browser.svg](browser.svg) |
| 22 | 电脑界面操作 | [computer.svg](computer.svg) |
| 23 | 查看图片 | [image.svg](image.svg) |
| 24 | 生成图片 | [image-generate.svg](image-generate.svg) |
| 25 | 调用子 Agent | [agent.svg](agent.svg) |
| 26 | 多 Agent 协作 | [collaboration.svg](collaboration.svg) |
| 27 | 发送协作消息 | [agent-message.svg](agent-message.svg) |
| 28 | 读取协作公告 | [board-read.svg](board-read.svg) |
| 29 | 发布协作公告 | [board-write.svg](board-write.svg) |
| 30 | 上下文与系统信息 | [context.svg](context.svg) |
| 31 | 上下文压缩 | [compact.svg](compact.svg) |
| 32 | 检查点 | [checkpoint.svg](checkpoint.svg) |
| 33 | 读取或使用 Skill | [skill.svg](skill.svg) |
| 34 | 扩展服务工具 | [extension.svg](extension.svg) |
| 35 | 未识别工具 | [tool.svg](tool.svg) |
| 36 | 请求用户回答 | [question.svg](question.svg) |
| 37 | 请求操作权限 | [permission.svg](permission.svg) |

## 语义边界

同一操作跨 Agent 共用图形；展开箭头、运行状态独立表达。图形映射在 [activity-icons.js](../../web/features/chat/activity-icons.js)。优先使用原生明确的 activityType、命令结构和条目类型，再按已核验的提供方工具名匹配；不会从标题、语言、正文或输出图片猜操作。原生 Write 可能覆写文件，不能直接当作新建。未关联的结果用独立工具输出；已关联结果沿用原工具。扩展服务未知调用用插头，其他未知调用用扳手。

这是一套可用的操作词汇，并不表示每个 Agent 都提供全部 37 种事件。使用具体图标不会赋予导航、发送、停止或权限审批能力。
