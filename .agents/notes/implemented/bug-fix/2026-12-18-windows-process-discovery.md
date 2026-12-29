# Agent Note: Windows 按路径查进程时避免反复启动 PowerShell

Status: implemented

## Problem

Windows 上，`DesktopApp.processes()` 只需要同一会话内的 PID 和可执行文件路径。每次检查都启动 PowerShell、查询 CIM 再转换 JSON，会让后台探测反复创建子进程。退出前的检查也走这条路径，不能靠延长缓存时间来减少查询。

## Decision

`bridge/platforms/windows/desktop.py` 在 `_rows(commands=False)` 中用 `K32EnumProcesses` 读取新的 PID 列表。`DesktopApp.processes()` 和 Antigravity 的 `_candidates()` 都从这里读取路径。后者直接调用 `_rows()`，只优化 `processes(matches)` 会漏掉这条后台查询。按网关进程所在的 Windows 会话筛选，读取完整 Unicode 路径，继续由调用方判断路径是否匹配。需要命令行的查询仍走原来的 CIM 路径。

使用 `PROCESS_QUERY_INFORMATION` 打开进程。在 Windows 10 的非提升权限对照中，较宽松的 `PROCESS_QUERY_LIMITED_INFORMATION` 还能读到 9 个 CIM 未提供路径的进程。保留较严格的访问要求，避免把这些进程也当成可操作的客户端。

同一进程的 CIM 路径可能保留 `\\?\` 前缀，`QueryFullProcessImageNameW` 则返回普通盘符路径。单项查询和批量清单通过 `image_key()` 比较完整路径。仅当 `samefile()` 确认扩展盘符路径与普通写法指向同一个文件时，两者才共用匹配键。网络路径、设备路径和无法验证的路径保持原有区分。调用方仍使用原路径和原命令行核验退出目标。

进程受保护或在查询期间退出时跳过该条。读取路径返回 `ERROR_GEN_FAILURE` 时，只有进程句柄确认目标已经退出才跳过。原生接口不可用、无法核验网关自身或出现意外的系统错误时，丢弃本次结果，重新用 CIM 查询。匹配函数只在取得清单后调用，匹配异常和 CIM 错误都向上传递。

## Alternatives considered

- 复用[客户端状态快照](2026-10-14-client-status-startup.md)可以省掉查询，但展示数据可能滞后，无法用于退出前的身份复核。
- 外部命令执行器可以复用已有命令管理能力，仍需实现进程查询并处理安装差异。网关直接使用系统接口，无需增加运行依赖。
- 直接去掉扩展前缀可以省去文件检查，但普通路径对尾随点和空格的处理可能改变目标。仅按文件名匹配还会混入其他目录的同名进程。

## Consequences

正常的路径查询不启动子进程。网关需逐个打开并释放进程句柄，快照和句柄的错误处理由 Windows 适配器负责。目标进程仍可能在返回后退出，控制操作继续执行原有的即时复核。

同一文件的两种写法同时出现在查询条件中时，两个清单项都会返回匹配的进程。批量展示继续向上报告解析错误，避免把无效 PID 当成空清单。若 Codex 的启动命令与所选路径写法不一致，退出前检查仍会阻止操作，避免把运行中的进程视为已经退出。

## Verification

运行 `python -B -m unittest discover -s tests -p test_windows_processes.py` 检查会话隔离、完整路径、缓冲区重试、句柄释放、失败回退和 Antigravity 候选发现。真实 Windows 验证需分别覆盖两个调用入口和打包网关的后台运行。按父进程统计每 150 秒新建的 PowerShell 进程，用启动日志区分路径查询和需要命令行的查询。对比稳定 PID 的路径时，只统计前后两次查询中 PID 和路径均未变化的进程。

在 Windows 上分别使用普通路径和扩展盘符路径启动独立测试程序，并用两种写法各查询一次。四种组合的单查和批查都应命中该进程，排除其他目录下的同名程序。只检查退出前快照，命令行不匹配时应拒绝继续。

## 既有笔记

已检索活跃决策中的进程清单、快照、查询与 `desktop.py`。[客户端状态读取](2026-10-14-client-status-startup.md)和[桌面事件刷新](2026-11-30-desktop-event-refresh-recovery.md)规定展示时机，本文只改变 Windows 查询方式。其他命中涉及不同平台、安装、升级或退出流程，原决定保持有效。

原生操作遇到包目录联接时，另见 [Windows 程序文件身份校验](2026-12-29-windows-executable-identity.md)。
