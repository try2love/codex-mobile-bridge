# Agent Note: Rust WSL 目标身份登记

Status: implemented

## Problem

发行版名称本身不能唯一标识 WSL Codex 数据：同一发行版可以运行多个 Linux 用户，也可以使用多个 `CODEX_HOME`。Python 已登记 HostId 由发行版、Linux 用户和 Linux 配置目录共同决定；若 Rust 只根据运行中发行版重建默认 `$HOME/.codex`，就可能把历史会话路由到错误用户或错误配置。

## Decision

`bridge-storage` 在新 Rust Gateway 私有资料目录中维护独立 `wsl-targets.json`，每条目标固定保存 `distribution`、`user`、`codexHome`、显示名和启用状态。读取验证文件形状、版本、大小、身份摘要与重复项；写入使用同目录原子替换，目标数上限为 32。`get` 只返回启用目标，停用只隐藏路由、不删除身份记录。

HostId 继续使用旧 Python `wsl:<32位摘要>` 契约：对 JSON 数组 `[distribution, user, codexHome]` 做 UTF-8 编码后计算 SHA-256，取小写十六进制前 32 位。数组分隔符保留 Python `json.dumps(..., ensure_ascii=False)` 的逗号后空格，字符串按兼容的非 ASCII JSON 转义编码，因此已登记 HostId 不因语言迁移改变。扫描运行中的发行版不会猜测或登记 user/home；登记只由用户提交经核验的明确身份。启用已停用目标前再次验证运行态和 helper 列表，失败不改变禁用状态；停用保留身份。运行态前置条件见[WSL 运行发行版探测](2026-12-18-rust-wsl-running-inventory-probe.md)，管理路由和 UI 契约见[WSL 只读 helper 路由](2026-12-18-rust-wsl-readonly-helper-routing.md)。

旧 Python registry 不会在 Gateway 启动时被静默读取、合并或覆盖。新旧 profile 目录仍相互隔离；如需迁移已有 WSL 登记，必须通过独立、有备份和回滚证据的显式导入流程完成。Windows Tauri 的预览、确认和幂等导入边界见[显式导入旧 WSL 目标](2026-12-21-rust-wsl-legacy-target-import.md)。旧 WSL 的被动读取与来源边界继续见[Codex 页内统一 WSL 接入](2026-10-24-codex-wsl-unified.md)，整体替换计划见[Rust + Tauri 网关迁移](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)。

## Alternatives considered

- 仅以发行版名称作为 HostId 可以免去目标配置文件，但无法区分发行版内不同 Linux 用户和多个配置目录，会把会话历史路由到错误的 Codex 身份。
- 使用 Rust 默认紧凑 JSON 序列化能直接摘要结构体，但会改变 Python 已生成的 HostId；因此显式保留旧 JSON 数组字节格式并用固定 ASCII/Unicode 向量回归。
- 启动时自动读取并导入旧 Python 登记能更快保留既有入口，但 Rust profile 目前禁止与旧网关目录并写，且自动导入缺少用户确认、备份与回滚证据；旧资料导入单独处理。

## Consequences

WSL Gateway 路由可通过稳定 HostId 精确解析到一个发行版、一个用户和一个 `CODEX_HOME`，未知或篡改的身份不会回退到本机、SSH 或默认用户。登记 API 只在用户明确填写并核验目录后保存，不自动导入旧 Python registry；已有资料迁移仍须单独备份和回滚。目标停用不删除历史身份，后续再启用会重新验证，不会因旧登记自动复活。

`cargo test --locked --offline -p bridge-storage` 的 20 项测试包括 ASCII/Unicode Python HostId 对照、身份/路径注入拒绝、私有登记读写、启停状态、旧 profile 默认 Codex 启用、损坏摘要和重复项拒绝。该证据不代表已连接真实 WSL 或导入用户原有登记。
