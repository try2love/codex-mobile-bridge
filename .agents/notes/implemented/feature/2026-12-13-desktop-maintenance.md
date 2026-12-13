# Agent Note: 桌面维护页的即时保存和二级导航

Status: implemented

## Problem

旧版把启动开关和 Codex 路径、登录设置放进同一份保存请求。直接在开关变化时提交这份请求会带上其他页面的草稿，还会让路径校验阻止启动设置生效。网页文件阈值组件自带表单和读取时机，无法跟随桌面资料目录切换清理尚未完成的请求。

## Decision

桌面启动设置使用独立的 `startup-settings`。主进程先核对资料目录并校验系统自启能力。Python 在与网络配置共用的文件锁内合并 `desktop.json` 的 `autoStart`，保留其他字段。系统登录项由 Electron 管理。开启登录自启同时启用应用自启，关闭时保留应用自启。通用保存表单不再提交这两个开关。

桌面用 `transferSettings` 读写阈值，网页继续用 `BridgeFileActions.mountSettings`。资料目录切换会关闭弹窗、清除日志与阈值，并作废旧启动、阈值和日志请求的回调。切换沿用原有目录选择器，原网关继续运行。

`advanced` 是侧栏入口。概览和维护主页都可直接打开 `updates` 或 `logs`，返回键和 Esc 回维护主页。登录与设备、应用与维护共用顶栏和返回键。历史版本下载与安装都使用更新器选中的候选 ID，下载结束后仍需用户发起安装。删除缓存时由主进程再核验占用状态。

## Alternatives considered

复用全局保存可以少加一个 IPC 操作，但要传入完整登录设置并重新校验运行路径，容易覆盖草稿。单独写启动字段让更新范围与用户点击的开关一致。

## Consequences

系统登录项和资料目录偏好分两步保存。系统拒绝注册时应用自启可能已生效，界面需要按真实快照恢复。更新缓存和渠道随应用管理，切换网关资料目录不会删除安装包。

验证见 `tests/test_desktop.py`、`tests/desktop-events.test.cjs`、`tests/desktop.test.cjs` 和浏览器的 `desktop-overview.spec.cjs`、`critical.spec.cjs`。浏览器用模拟宿主验证弹窗、操作和导航，系统登录项注册和安装器交接由平台测试覆盖。
