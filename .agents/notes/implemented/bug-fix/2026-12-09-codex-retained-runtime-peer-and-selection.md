# Agent Note: 独立 Codex 运行时的对端核验与 CLI 来源

Status: implemented

## Problem

[Issue 317](https://github.com/try2love/codex-mobile-bridge/issues/317) 的 Windows 接入使用私有完整运行时副本，网关却仍要求管道对端 EXE 路径与自身相同，导致服务已 ready、网关仍无法附加。hosted 控制管道和旧元数据管道都有这个矛盾。

另有两个共性原因：启动参数分类把不等待 initialize 的 `--startup-oauth`、独立 `--startup-sign-out` 当作长连接；Windows 自动发现可能按下载缓存修改时间选择旧 CLI。Mac/Linux 共用启动参数和 Catalog，因此不能只在 Windows 初始化按钮旁绕过错误。

## Decision

保留完整独立副本。冻结配置分别记录长期 adapter 命令和生成配置时的 `gatewayExecutable` 安装位置。Windows 原生传输仍核验 OS 提供的同用户、交互会话、PID 和创建时间；共享 local-service 层仅提供显式对端策略回调，默认同 EXE 规则不变。Codex 层核验私有配置、完整副本及角色来源。网关核验真实管道服务端与 active adapter 一致后才发送控制令牌；服务端只接受登记位置或完整内容相同的运行时。核验结束再次检查进程代次。

登记位置允许原位更新后的网关连接旧 adapter，不能据此替换旧副本或启动第二个 writer。没有安装位置的旧配置只允许完整运行时一致，不在读取中迁移；不只比较 EXE 名称或摘要。内容摘要由实际文件、依赖、资源和链接生成，没有预写哈希或版本名单。Mac/Linux 保留私有 Unix socket 和进程核验，不套用 Windows 路径相等条件。原生签名、祖先进程核验和任务保护不变。

共享参数分类仅识别确切的一次性动作，原样透传参数、输入输出和退出码；`--startup-client-info` 等元数据与未知服务参数不被误排除。共享 CLI 选择优先重新核验的当前 App 记录，再使用对应安装的 CLI，最后才使用下载缓存。显式来源保持优先。Catalog 按私有来源文件变化更新缓存，缓存只用于元数据选择，不代替实时 owner 核验；Windows 普通启动和遗留辅助调用每次重新验证来源。SSH 独立 helper 不携带本机发现逻辑。

初始化失败保留最后失败阶段与原因；服务端拒绝对端时记录本机诊断，不输出令牌、账号内容或聊天载荷。

## Alternatives considered

- 删除独立副本或只复制 EXE 会重新引入升级时延迟读取旧归档失败，因此保留完整 PyInstaller 目录与旧代存活。
- 全局取消路径检查、仅比较进程名，或接受任意同用户客户端，会扩大其他本机服务的信任范围。仅 Codex 提供角色核验，其他调用者维持原规则。
- 固定 CLI 版本、固定哈希或把常量移到配置不能解决升级来源问题；使用当前安装与实际存活记录。
- 只按磁盘最新版本切换会把仍运行的旧 App 与新 CLI 混用；先保留已核验活动来源，再随安装发现变化。

## Consequences

独立副本与原安装位置可区分，升级不再因两者路径不同而拒绝合法连接。完整目录校验有首次 IO 成本，继续复用基于文件元数据的摘要缓存。旧 adapter 不会热更新；第一次使用新规则仍需在任务结束后正常重新初始化，安装新版网关不能替代运行中的旧代码。

## Verification

Windows 冻结夹具在交互桌面使用真实命名管道验证 hosted 与 legacy：不同路径读取成功、原安装目录内容变化后仍能重连、依赖改变的无关副本被拒绝、拒绝后合法连接仍恢复；配置和活动记录不变。临时任务已删除。夹具采用合成原生 JSONL 执行器，不代表真实 Codex GUI、账号切换或 Computer Use 端到端验收。

Mac 使用现有官方 Mach-O CLI、包内签名 Node、独立 home 和 loopback 模型完成生产 Bridge 历史、发送、重连、编辑、中断及审批取消；配置保持原字节。没有使用真实聊天或模型账户。包内 `bin/codex` 包装入口未通过执行映像核验，改用同一安装的规范 Mach-O 入口后通过，没有修改身份校验来迎合夹具。

源码回归覆盖三端启动透传、完整副本及角色拒绝、CLI 来源刷新、SSH 独立源码、任务保护和模块边界，记录位于 `.tmp/issue317-20261209/`。扩展发现测试中的两条旧 DSH 用例仍引用已移除的 `PREVIOUS_SOURCE` 和旧错误文案，与本轮未改动的 DSH 模块不匹配，未作为通过依据。

最终每个平台运行同一组 303 项定向回归：macOS Python 3.9 为 297 通过、6 跳过；Linux Python 3.10 为 298 通过、5 跳过；Windows Python 3.9 与 3.11 各 245 通过、58 跳过，无失败。跳过项按平台和原生夹具条件列在日志中。Linux 未做真实 GUI 完整联调。笔记树、格式和归档校验全部通过；npm 入口受本机缓存权限限制，直接用现有 Node 执行相同三份校验器，没有安装工具。

## Related decisions

- [运行时独立副本](../architecture/2026-12-04-codex-adapter-bundle-retention.md)：保留完整副本与旧代不回收，补充推广到 Windows/Linux 后的角色核验。
- [GUI 环境登记](2026-12-09-codex-gui-environment-registration.md)：保留当前加载与未来启动登记的区分，补全一次性命令分类。
- [持久普通启动修复](2026-12-01-persistent-codex-launch-repair.md)：保留初始化锁、显式恢复和未知任务保护。
- [原生版本兼容](2026-11-14-native-version-compatibility.md)：保留能力检测，不以静态版本或哈希允许列表替代。

检索未发现同范围未决提案；无关的接入架构与各客户端决策不改动。
