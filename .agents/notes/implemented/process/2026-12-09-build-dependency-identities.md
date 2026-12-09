# Agent Note: 构建依赖独立锁定与完整性校验

Status: implemented

## Problem

Android 测试 JSON 依赖在五个脚本中重复定义摘要，TLS verifier AAR 又在 CI 和本机构建中各自定义。部分检查使用 Python assert，优化模式会去掉检查。ZXing 的本机构建依赖下载目录旁的 SHA-1 文件，和 CI 使用的已审查 SHA-256 不一致。

## Decision

`scripts/build-dependencies.json` 统一保留已审查的版本、固定来源和预期 SHA-256。`build_dependencies.py` 只读取锁定数据和校验文件，不下载、不从实到文件生成预期摘要。JSON 测试依赖、TLS AAR、Harmony 工具包及 ZXing 保持原来的版本和独立预期 SHA-256，没有升级第三方软件。

所有入口用同一校验函数；校验不匹配抛出异常，Python 优化模式也不能跳过。ZXing 的本机构建改用和 CI 一致的 SHA-256，不再信任旁置 SHA-1 文件。Harmony 仍限制下载域名、包名和固定元数据来源，再校验下载包；源码 ZIP 同步带上新的 helper 和锁定文件。

本决定与 [DSH 来源登记](../architecture/2026-12-09-dsh-installation-provenance.md) 的用途不同：供应链预期摘要必须独立于下载内容，不能为了消除业务指纹白名单而删除下载校验。Git 来源提交仍负责复现，不把固定源码修订误作客户端兼容白名单。

## Alternatives considered

- 继续在每个脚本维护相同摘要：没有加载依赖，但升级时容易遗漏，拒绝继续复制。
- 下载后计算摘要并写入锁：能自动生成锁，但不能验证下载内容来自已审查产物，拒绝采用。
- 保留旁置 SHA-1：可以兼容旧缓存目录，但仓库已具备更强的独立 SHA-256，因此复用它，不更改现有缓存文件。

## Consequences

更新依赖只需审查一份锁定记录；仍需独立确认预期摘要，不新增自动信任工具。损坏、截断、追加内容和未知依赖均拒绝，优化模式实际子进程也执行校验。本轮不下载工具、不编译发行包、不修改用户的本地工具或签名资料。

## 记录审计

- [来源与能力分离](../../implemented/architecture/2026-12-09-client-provenance-and-capabilities.md)：分项实现，本篇承担构建锁定部分；Claude 原生验收由独立记录说明。
- 其他活跃笔记没有独立的重复依赖摘要决定，无需新增通用供应链框架。
