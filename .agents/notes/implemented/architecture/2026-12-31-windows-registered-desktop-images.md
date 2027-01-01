# Agent Note: Windows 从当前用户的安装登记核对桌面程序和内置 CLI

Status: implemented

## Problem

商店安装的 Codex 将桌面程序放在包的 app 目录，内置 CLI 放在 resources 目录。两者可能都叫 Codex.exe。WindowsApps 还可能允许访问已知文件，却拒绝枚举上级目录。只扫常见目录会漏掉正在使用的桌面程序，按文件名选择则可能把 CLI 当成桌面程序。

## Decision

Windows 在[常见位置扫描](2026-12-22-rust-tauri-windows-client-install-snapshot.md)之外，通过 GetPackagesByPackageFamily 和 GetPackagePathByFullName 查询当前用户的 Codex 和 Claude 包。每个包需要可核验的资源包或应用清单。Codex 在同一个 app 目录优先选 ChatGPT.exe，其次选 Codex.exe。Claude 只选 Claude.exe。桌面候选路径去重后仍由原版客户端页投影。选择程序另验文件、版本资源和安装来源。

[Hosted 连接](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)只使用选定桌面程序同目录下的 resources/codex.exe。注册包路径核验在查找两个程序前后比对包、app 和 resources 三个目录的对象身份，只接受其中精确的两个映像。运行时持有只读映像句柄并重新检查路径。按登记自动查找内置 CLI 时有多个不同候选就拒绝推断。发现安装仅用于选择候选，接入还要验证[进程代次和用户身份](2026-12-21-windows-codex-process-snapshot.md)、资料目录及原生连接。

## Alternatives considered

扫描 WindowsApps 能发现其他安装渠道，但目录访问权限和多用户登记让扫描结果难以归属。借用 PATH 上的 CLI 能启动独立服务，却无法证明它属于当前 App 的执行链。

## Consequences

商店安装和普通安装可共用原版桌面选择入口。包更新、目录替换或缺失内置 CLI 会中止当前选择的核验，需要重新获取安装信息。登记查询增加了 Windows 专用代码，权限范围限于固定产品和当前用户。

## Verification

合成包用例覆盖同名 GUI 和 CLI、资源缺失、首选映像、跨包路径和多候选拒绝。Windows x64 的 registered_msix_pins_the_selected_gui_and_its_bundled_runtime 在本机登记上只读核验两个映像及进程快照。官方 App 运行专项另用比对过三个文件摘要的独立副本。真实 Claude 商店包仍需在安装该包的 Windows 环境验收。
