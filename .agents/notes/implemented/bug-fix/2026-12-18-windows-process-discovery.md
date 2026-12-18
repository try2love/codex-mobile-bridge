# Agent Note: Windows 按路径查进程时避免反复启动 PowerShell

Status: implemented

## Problem

Windows 上，`DesktopApp.processes()` 只需要同一会话内的 PID 和可执行文件路径。每次检查都启动 PowerShell、查询 CIM 再转换 JSON，会让后台探测反复创建子进程。退出前的检查也走这条路径，不能靠延长缓存时间来减少查询。

## Decision

`bridge/platforms/windows/desktop.py` 在 `_rows(commands=False)` 中用 `K32EnumProcesses` 读取新的 PID 列表。`DesktopApp.processes()` 和 Antigravity 的 `_candidates()` 都从这里读取路径。后者直接调用 `_rows()`，只优化 `processes(matches)` 会漏掉这条后台查询。按网关进程所在的 Windows 会话筛选，读取完整 Unicode 路径，继续由调用方判断路径是否匹配。需要命令行的查询仍走原来的 CIM 路径。

使用 `PROCESS_QUERY_INFORMATION` 打开进程。在 Windows 10 的非提升权限对照中，较宽松的 `PROCESS_QUERY_LIMITED_INFORMATION` 还能读到 9 个 CIM 未提供路径的进程。保留较严格的访问要求，避免把这些进程也当成可操作的客户端。

进程受保护或在查询期间退出时跳过该条。读取路径返回 `ERROR_GEN_FAILURE` 时，只有进程句柄确认目标已经退出才跳过。原生接口不可用、无法核验网关自身或出现意外的系统错误时，丢弃本次结果，重新用 CIM 查询。匹配函数只在取得清单后调用，匹配异常和 CIM 错误都向上传递。

## Alternatives considered

- 复用[客户端状态快照](2026-10-14-client-status-startup.md)可以省掉查询，但展示数据可能滞后，无法用于退出前的身份复核。
- 外部命令执行器可以复用已有命令管理能力，仍需实现进程查询并处理安装差异。网关直接使用系统接口，无需增加运行依赖。

## Consequences

正常的路径查询不启动子进程。网关需逐个打开并释放进程句柄，快照和句柄的错误处理由 Windows 适配器负责。目标进程仍可能在返回后退出，控制操作继续执行原有的即时复核。

## Verification

运行 `python -B -m unittest discover -s tests -p test_windows_processes.py` 检查会话隔离、完整路径、缓冲区重试、句柄释放、失败回退和 Antigravity 候选发现。真实 Windows 验证需分别覆盖两个调用入口和打包网关的后台运行。按父进程统计每 150 秒新建的 PowerShell 进程，用启动日志区分路径查询和需要命令行的查询。对比稳定 PID 的路径时，只统计前后两次查询中 PID 和路径均未变化的进程。

## 既有笔记

已检索活跃决策中的进程清单、快照、查询与 `desktop.py`。[客户端状态读取](2026-10-14-client-status-startup.md)和[桌面事件刷新](2026-11-30-desktop-event-refresh-recovery.md)规定展示时机，本文只改变 Windows 查询方式。其他命中涉及不同平台、安装、升级或退出流程，原决定保持有效。
