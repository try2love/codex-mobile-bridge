# 开发与验收

从 [架构导航](docs/architecture/README.md) 定位功能、客户端和平台，再改代码。一次改动解决一个明确问题；不要把功能、UI 重做、依赖升级和架构重排混在同一个 PR 中。

## 工作目录

- 日常保留一个独立的主仓库，`main` 同步经验证的上游改动，并维护本分支已验收的本机、直连和云接入功能。短期分支用于具体任务；额外工作树仅在确有隔离需要时创建，完成后清理。
- `.tmp/<任务名>/` 存可重建的本轮夹具、日志和产物；`.local/` 存私有运行数据、签名、工具和必要的恢复归档。两者不提交。
- 旧路径仍被进程使用时保留它。清理前检查独有提交、未提交文件和活动进程；先验证恢复副本，再删除旧代码。
- 保留完整 Git 历史。新主仓库不得借用即将清理的对象库；`git fsck --full` 应通过，`.git/objects/info/alternates` 不应指向旧工作区。

## 修改边界

- Rust 客户端按[架构导航](docs/architecture/README.md#rust-客户端预览)维护。Windows x64 本地观察用同路径预览替换与回滚按[Windows 说明](docs/windows-rust.md)执行；正式安装与升级另行验收。根工作区与移动端和 VNT 的 Cargo 锁文件分离。新依赖先检查 `node scripts/check-rust-boundaries.cjs`，不得将 Tauri、Axum 或数据库引入领域层。只读适配器不声明原生写权限；运行时不回调 Python 或 Electron 补齐缺失能力。

- 跨本机、直连和云接入的共用行为在共享模块维护，对受影响的入口一起验证。同步上游时核对各自的功能与约束，处理文本冲突后继续检查整个行为差异。见[统一维护范围](.agents/notes/implemented/process/2026-11-30-unified-maintenance-scope.md)。
- 开始任务时读取 `.agents/skills/` 中适用的项目 Skill。非平凡行为、架构、跨文件契约、流程工具链、测试策略或数据格式改动，按 [Write Notes Like DeepSeek](.agents/skills/write-notes-like-deepseek/SKILL.md) 同步决策笔记；Apple 平台和跨平台界面设计工作按 [Apple Design](.agents/skills/apple-design/SKILL.md) 评审。
- 平台模块只处理系统操作，不导入上层业务、客户端、HTTP 或应用组装模块。
- 客户端协议差异留在对应 provider 内；共享业务规则不要复制成三个平台版本。
- [历史依赖例外](docs/architecture/dependency-exceptions.json) 精确到文件和符号，不是新代码的通用许可。新增例外必须有单独的设计与回归说明；移除旧依赖时同时删除例外。
- 保留 owner/provider/auth/cwd、只读不激活、未知写入不重放、认证/CSRF 与文件边界等既有契约。
- 非平凡的行为、契约或测试策略变化，随代码维护 `.agents/notes/` 决策记录；纯样式、文字或机械改动不需要新建记录。

## 验收

先运行与改动直接相关的用例，再运行必要的共同回归。入口和局限见 [tests/README.md](tests/README.md)。

- `npm run verify-notes` 检查决策笔记目录、格式与归档封印；每个 PR 都会自动运行。

- 用 `cargo test --locked --workspace --all-targets --no-fail-fast` 和 `npm run test:desktop` 运行 Rust 与前端回归。模块边界由 `npm run test:boundaries` 检查。
- 浏览器回归实际运行生产资源与合成请求，覆盖 Chromium/WebKit 宽窄视口；只加载脚本不算通过。
- PR 按 `rust/tools/src/bin/ci-test-scope.rs` 的路径规则选择检查。纯 Web CSS 运行资源/布局与浏览器回归，跳过后端、桌面逻辑和原生编译；共享契约、依赖、CI 与未知路径保守扩大范围。Android/iOS 源码分别触发对应编译，共享移动资源触发两端。
- `desktop-tests` 保持现有必需检查名，汇总所有所选检查；失败、取消或意外跳过不能算通过。主分支、版本标签及手动触发运行完整检查；普通分支推送不再与 PR 重复触发全量工作流。
- WebKit 桌面运行时不是 iPhone 真机；编译成功不代表签名、安装或原生权限通过。剪贴板、菜单、通知、键盘和后台行为仍需对应设备验收。
- PR 写明实际执行、跳过和未执行的验证。失败先区分产品缺陷、夹具前提和执行环境；不要改产品行为只为让测试变绿。
