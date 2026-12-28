# Agent Note: 同步 Preview 4 到 Rust/Tauri 迁移分支

Status: proposed

## Problem

上游默认分支仍指向 2.2.3，用户指定的发布线 `release/v2.2.4-preview.4` 位于 `bdb512f9`。从本地 `f1830dd3` 到该提交共有 347 个新提交。发布线更新原版桌面、客户端与手机配对，同时改动正在迁移的 Python 运行入口、资源与验收脚本。

## Proposal

在独立 Git 工作树将迁移工作快照与发布线合并，保留上游历史。按功能核对共享 Web、桌面桥、Linux CLI 和旧版发布流程。保留 Tauri 本机命令、独立 Linux CLI 网关、来源与认证边界，以及原版桌面界面。发布线的 HTTPS 配对、配对码权限和原设备审批需要在相应 Gateway 路径验证。合并完成且工作树可验证后更新 `refactor/rust-tauri`。

同步规则见[统一维护范围](../../implemented/process/2026-11-30-unified-maintenance-scope.md)，运行时验收见[迁移方案](../architecture/2026-12-16-rust-tauri-gateway.md)。[已发布包升级](../../implemented/testing/2026-11-18-published-package-upgrade.md)描述升级后原资料和设备校验。

## Alternatives considered

逐个挑选发布改动便于先引入独立修复，但会遗漏发布线全量历史及无文本冲突的关联改动。直接在当前工作树快进再恢复迁移能少用一个工作树，但大量重叠的删除、新增和修改会让原验证现场无法继续使用。

## Acceptance criteria

目标分支包含 `bdb512f9`。处理每个合并冲突及自动合并后的跨层调用。确认 Windows Tauri 原版界面、Linux CLI 唯一网关入口、账号权限、HTTPS 配对和原设备审批，运行模块边界与决策笔记校验。记录没有执行的平台与发行验证。

## Risks

上游版本号、发布下载清单和安装目录注册需要保持一致。上游旧 Electron/Gateway 测试中的检查须落到相应 Rust 或兼容入口，不能借同步扩大 Tauri 或网关权限。
