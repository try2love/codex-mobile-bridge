# Agent Note: 发布构建的原生优化与符号边界

Status: implemented

## Problem

独立鸿蒙 Test 使用 Debug Rust 与未剥离的 C++ 模块，81.5 MB 原生库保留内部符号，并导出约8.8万个 Rust/C++ 符号。直接把 Test 改名发布不能得到合适的发布体积。Android 和网关 Rust 的原有 Release 只移除 debuginfo，仍保留静态符号表。

## Decision

网关及手机共享 Rust 的 Release 使用 thin LTO 和 symbols 剥离。Android JNI 以优化和剥离选项构建，Java 不生成调试表；普通 APK 仍使用既有 R8 Release 和原有签名。iOS 的项目级 Release 优化、关闭调试信息生成并在链接后剥离非全局符号，主应用和两个扩展继承相同配置。网关 Swift 辅助程序剥离后签名并执行既有 self-check；Windows C# 辅助程序明确启用优化、关闭调试生成。

鸿蒙 N-API 模块通过版本脚本只导出 RegisterBridgeCloud。Rust 的 C ABI 由同一模块内静态链接解析，不供其他动态库调用；构造器注册的 JavaScript 回调仍由 napi_define_properties 绑定。版本脚本隐藏内部符号后允许链接器回收未用节。Release 链接和 Hvigor 继续剥离符号。调试用工程配置仍可开发，发布脚本始终选择 Release。

发布安装包不携带 dSYM、PDB、Debug 产物或 Test 身份。正常错误处理和资源许可保留；Test 专用诊断按既有应用身份或元数据关闭。修改发布构建不改变网络、通知、缓存及凭据行为。未签名 iOS/Harmony 产物不能作为签名安装或真机验收的证明。

## Alternatives considered

仅对旧 Debug 库运行 strip 能去掉部分静态符号和 DWARF，改动少，但未优化机器码、过量动态导出和由此保活的代码仍在，故使用 Release 重建及导出约束。任意重压缩 HAP 可能减小下载量，但脱离 SDK 打包和装载约束；继续使用官方打包格式，在本轮先解决确定的原生构建膨胀。

## Existing notes

- [鸿蒙原生云边界](../architecture/2026-12-06-harmony-cloud-native-boundary.md)：部分重叠，本篇规定发布链接；该篇继续定义凭据与协议边界。
- [Intel macOS 静态密码库](2026-11-08-intel-macos-static-crypto.md)：部分重叠，保持其目标架构和系统依赖限制。
- 搜索活跃笔记的 strip、debugSymbol、发布符号与 Release 构建；其余命中为业务文本或与本篇无关的功能，不迁移或删除。

## Verification

发布验证检查最终包的版本、应用身份、调试开关、原生节与实际导出列表，并对照资源与源码清单。构建前后对受保护的正式应用、独立 Test、冻结 Android 和 UI 工作树做哈希核对。具体构建结果与未完成验收记录在本次发布候选清单，不将源码检查称为真机通过。

## Consequences

安装包不再携带用于调试的原生信息，内部 ABI 也不作为动态接口暴露；代价是发布二进制的现场符号化能力降低。未来增加跨动态库入口必须明确调整导出白名单，不能恢复全量导出。桌面多平台产物仍由对应平台构建，远端产物在托管 runner 汇总验证。

最终 Mach-O 审计保留 Apple strip 明确插入的 `N_OPT radr://5614542` 兼容标记，只豁免精确类型、名称和值，不将其误报为残留调试信息；其余调试节与符号继续检查。[Apple cctools源码](https://github.com/apple-oss-distributions/cctools/blob/main/misc/strip.c)解释该占位符避免间接符号使用索引0。发布候选的实测结果与待验收项见[本地候选清单](../../../../docs/preview3-release-candidate.md)。
