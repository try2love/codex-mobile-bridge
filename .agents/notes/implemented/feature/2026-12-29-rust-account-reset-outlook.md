# Agent Note: Rust 网关按原账号页的开关读取公共重置动态

Status: implemented

## Problem

原版工作台在外观设置中分别开启 Codex 预测和 Gemini 公告。Rust 账号页只读当前身份，打开卡片的请求被拒绝。两类公开数据来自第三方，若复用账号客户端，可能携带认证信息。预告或推测也不足以恢复消耗额度的任务。

## Decision

沿用原版工作台设置和账号卡片。网关按服务实例共享两个独立缓存，开关和提醒基线保存在本机资料目录。只有显式开启后才访问固定 HTTPS 来源。提醒沿用网关第三方通道，按事件和目标去重。账号身份、额度和会话写入授权各自独立。Tauri 桌面退出即停，网关设置由 Linux CLI 服务负责。

登录后通过 `GET /api/accounts?resetForecast=1` 打开 Codex 卡片，手动刷新使用 `resetForecast=refresh`。Gemini 卡片从 `/api/accounts/gemini-reset` 独立读取。每个来源在同一时刻只允许一次请求，常规查询间隔 30 分钟，手动冷却 60 秒，收到限流响应后按更晚的重试时间执行。关闭后停止发起查询，已在途的查询可以更新缓存。投递前再核对当前开关、提醒基线和事件。旧响应无法触发提醒。

## 当场审计

[原版重置动态](../../implemented/feature/2026-10-28-reset-outlook-local-trial.md)规定来源、手动冷却、提醒基线和旧缓存展示。[只读账号路由](../../implemented/feature/2026-12-19-rust-codex-readonly-accounts-route.md)和[活动账号行](../../implemented/feature/2026-12-19-rust-codex-readonly-account-row.md)保留本机身份边界，公开预测另行授权。[桌面账号页](../../implemented/feature/2026-12-20-rust-tauri-readonly-codex-account-page.md)仍是本机命令。活跃提案与否决记录没有其他覆盖这两项来源的决定。

## Alternatives considered

让每台设备直接读取可省去服务端缓存，但后台提醒无法共享重试时限，用户还会从不同网络重复访问外站。给只读账号页开放通用写入口能少改前端分支，却会同时放开账号管理。仅开放重置卡片自己的开关和提醒字段。

## Verification

Windows 与 Debian 的网关、通知和来源专项各 7 项通过。合成响应覆盖原帖身份、翻译、冷却、退避、旧缓存和各投递目标的去重。原版账号界面 98 项通过，Chromium、WebKit 宽窄视口 20 项通过。

Debian 在独立资料目录运行 `bridge-cli` 和 Codex 0.180.0。通过回环登录验证同源、CSRF、参数白名单、身份只读、独立开关和停服重启。隔离代理在关闭时未收到重置站点连接，开启后连续三次刷新，每个来源收到一次连接。代理拒绝外网访问，真实站点内容与第三方通知送达待验收。

## Consequences

所有登录设备共享刷新进度和提醒基线，减少重复查询。站点字段变化会使卡片停留在旧缓存，重新开启后也可能看到旧公告。个人账号和自动继续决策始终以原生证据为准。
