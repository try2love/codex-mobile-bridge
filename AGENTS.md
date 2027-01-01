# 项目开发导航

本分支统一维护桌面控制台、直连与云接入。多个入口共用的行为在共享模块修改；各入口适配各自的认证、权限和传输。同步 `try2love/codex-mobile-bridge` 时按功能与验收结果处理差异，保留本分支已验收的通用改动。规则见[统一维护范围](.agents/notes/implemented/process/2026-11-30-unified-maintenance-scope.md)。

先读 [docs/architecture/README.md](docs/architecture/README.md)，按功能、客户端和操作系统定位改动。根目录 [ARCHITECTURE.md](ARCHITECTURE.md) 是迁移前 Python/Electron 行为参考，不代表 Rust 客户端现状；Rust 运行约束以平台预览文档和实现笔记为准。

开发与验收流程见 [CONTRIBUTING.md](CONTRIBUTING.md)。新增依赖须通过模块边界检查；不要通过扩大例外清单掩盖无关跨层调用。

- Web 的宿主适配归 `web/hosts/`，宽窄布局归 `web/layouts/`，两端共同注入脚本归 `mobile/shared/web/`。遵循各自 `AGENTS.md`；原生运行环境与窗口尺寸必须独立。
- `bridge/features/` 放共享业务；`bridge/clients/` 放 Codex、Claude、DeepSeek 协议；`bridge/platforms/` 放原生系统操作。遵循目标平台子目录的 `AGENTS.md`。
- 平台实现不能反向导入客户端或业务模块。共用规则不复制到各系统；操作系统指本机还是 SSH 目标，必须分清。
- 保留原桌面会话的 owner/provider/auth/cwd；被动读取和通知不得启动或切换会话。发送/授权/停止不得加入只读请求合并。写入结果未知不得自动重放。
- 停止应用、切换账号、恢复接入前即时核验进程身份和任务；展示缓存不能作为安全判断。认证、配对、CSRF、文件边界、重定向限制不能为了某系统适配而放宽。
- 运行时、构建和验收入口由 Rust 与原版网页资源提供。`cargo run --locked -p bridge-tools --bin python-residual -- --strict` 核对源码与调用点。
- 迁移网页资源时保持公开 URL 与脚本顺序，同步 `web/assets.json`、固定资源白名单和桌面资源清单。SSH 注入的源模块必须保持远端独立可执行，同步 `scripts/gateway-resources.json`。
- 验证入口见 [tests/README.md](tests/README.md)。`cargo test --locked --workspace --all-targets --no-fail-fast` 运行 Rust 全量回归。`npm run test:desktop` 自动发现真正的 Node 测试。浏览器夹具单独运行，不可将加载或空跑算作通过。
- 真实客户端操作、构建、安装、推送、版本号及发布按本次用户授权范围执行。源码整理不隐含这些授权。
- `.tmp/` 放临时测试文件；`.local/` 放本机运行数据与本地归档；二者均不提交。不要提交凭据、聊天数据、安装包或测试截图。

## Code Review Rules

- 在 GitHub 上审查 PR 时（包括自动审查），请用简体中文撰写审查摘要、问题标题、行内评论和修复建议。代码、标识符、文件路径、错误原文和优先级标记保持原样。

## 项目级 Agent Skills

团队共用的 Skill 固定在 `.agents/skills/`，以仓库内快照作为共同版本。开始任务时读取适用的 `SKILL.md`：非平凡改动遵循 `write-notes-like-deepseek`；涉及 Apple 平台或跨平台界面设计、评审时使用 `apple-design`。来源提交与更新方式见[项目 Skills 清单](.agents/skills/README.md)。
