# Agent Note: 本机客户端可单独选择程序路径

Status: implemented

## Problem

[问题 #354](https://github.com/try2love/codex-mobile-bridge/issues/354) 中的联接指向同一个程序，进程校验需要识别这种关系。另一个独立问题是同机存在多个安装或安装位置不在扫描范围时，用户无法纠正默认选择。新增一份客户端配置会改变会话和账号归属。

## Decision

电脑端通过本地客户端管理通道选择程序。网关提供能力标记，只有打开对话框时才读取具体路径。默认接入按应用保存，Antigravity 的 App、IDE 和官方 CLI 分开。Codex 沿用账号管理的桌面程序记录和来源，其他应用沿用发现设置。独立配置、WSL、SSH、显式 CLI 运行时、第三方 DSH 绑定和接入开关继续由各自的入口管理。

手动选择时解析本机绝对路径，核对应用类型及安装证据。Windows 区分桌面程序、命令行程序和包内启动器，macOS 核对包及其主程序，Linux 只接受可识别的程序映像。保存前重新检查原选择、登录和运行状态，旧程序仍在运行时保留原路径。用户可以恢复自动识别。手动路径失效时保留选择，只有同一应用包内的更新或可唯一核对的已注册程序才能跟随升级。

## Alternatives considered

- 在每个账号面板各保存一次路径，会让扫描、启动和退出使用不同的程序。
- 按文件名寻找相似安装，会在手动选中的应用被移除后悄悄切换副本。

## Consequences

原有客户端无需迁移。程序路径选择只修正安装识别，不启动或重启程序，不授予远程选择宿主可执行文件的能力。连接和退出仍要独立核对真实进程、用户、窗口与接入状态。旧网关缺少能力标记时隐藏入口。

## Verification

`test_application_paths.py` 覆盖选择、重扫、路径失效、恢复、并发编辑、登录与进程保护。安装升级和发现套件验证旧记录、包版本轮换及安装缓存。桌面浏览器用例验证旧网关、错误后保留输入和各程序选择。Windows 使用跨盘联接和隔离进程验证当前程序退出前后的行为。

## 相关记录

- [安装发现](../bug-fix/2026-11-10-client-inventory-and-agy-discovery.md)及[显式扫描](../bug-fix/2026-11-16-desktop-scan-current-installation.md)继续负责自动选择。
- [独立配置](../architecture/2026-11-05-independent-client-instances.md)决定资料归属。[接入更新](../architecture/2026-12-28-client-component-updates.md)负责空闲检查。[Windows 程序身份](../bug-fix/2026-12-29-windows-executable-identity.md)负责操作前的核验。
