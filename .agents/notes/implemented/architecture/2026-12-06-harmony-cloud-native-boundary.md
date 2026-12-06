# Agent Note: 鸿蒙复用共享 Rust 云协议与设备密钥封装

Status: implemented

## Problem

鸿蒙只有直连网页壳，缺少 Android/iOS 使用的原生云账号、电脑配对与传输。直接在 ArkTS 复制协议会分化账号刷新、通知与 VNT 退避行为；把多账号 JSON 直接放入 Asset Store 又会超过其单条 secret 大小约束。

## Decision

鸿蒙使用 N-API 连接已有共享 Rust 云库，账号管理命令进入同一串行队列。网络变化调用独立的取消入口，不等待登录或目录请求。ArkWeb 不得到账号管理接口、vault 路径或登录令牌；网页只能使用当前云视图的回环能力，仍执行精确 origin、路径、主框架、页面代际和前台校验。

Asset Store 保存 32 字节随机设备密钥，策略为 DEVICE_UNLOCKED、SYNC_NEVER。账号 JSON 保存在应用私有目录，以 XChaCha20-Poly1305 加密，格式为 CMBV1、24 字节随机 nonce 和认证密文；密文读取上限 4 MiB。保存使用 0600 临时文件、fsync、原子替换和目录同步，写入失败使云操作失败。错误密钥或篡改不回退到明文，也不将旧 vault 当作空账号覆盖。此模块仅为 OHOS 与主机测试编译，Android/iOS 保留各自存储实现。

档案身份由 Rust 返回的稳定 archiveOrigin 和已核验 gatewayId 派生；重建回环端口不会改变本机缓存或通知游标的身份。预览只读规则复用[缓存先显示](../bug-fix/2026-12-06-cloud-cache-first-entry.md)，网络恢复与通知路由复用[云通知与切网恢复](../bug-fix/2026-12-05-cloud-notification-and-network-recovery.md)。独立 Test 诊断有界、默认关闭，不记录密钥与聊天内容。

构建使用已安装 OHOS native SDK 和 Rust 标准库；构建脚本不安装工具。源码包包含共享 Rust、VNT、锁文件和许可；HAP 必须包含 ARM64 原生库与生成资源。独立 Test 修改安装身份、名称和版本，正式源项目身份不变。

## Alternatives considered

在 ArkTS 复制云协议可以避免 Rust 工具链，但会维护第二份刷新、通知与重连状态机，不能直接继承冻结安卓的修复，因此采用原生桥。将整个账号 JSON 存 Asset Store 能减少文件格式，但多账号与凭据增长超出小型 secret 用途；使用设备密钥封装私有文件，代价是需要维护原子写入和版本格式。用普通 preferences 保存账号最简单，却会将长期凭据明文落盘，不采用。

## Existing notes

- [鸿蒙实验壳](../feature/2026-11-21-harmony-experimental-shell.md)：部分重叠，保留独立安装身份与共享页面，本篇增加原生云层。
- [鸿蒙原生离线](../feature/2026-11-24-harmony-native-offline.md)：部分重叠，继续使用其 Asset Store、RDB 和主框架边界；云凭据采用本篇专用封装。
- [原生云入口](../feature/2026-11-30-native-cloud-entry-restoration.md)：部分重叠，复用协议与回环能力，不替换 Android/iOS 存储。
- 检索到的桌面密钥存储、云账号网页清理及已拒绝的手工配对退役决定，目标和信任边界不同，保留原状。

## Verification

Rust 主机测试执行密文往返、刷新替换、错误密钥和篡改拒绝。鸿蒙组件测试执行生产 CloudConnection、CloudScope、GatewayHttp、通知路由和真实 SQLite 预览；原生 C++/Rust 与 ArkTS 编译生成未签名 HAP。签名、Asset Store 真机生命周期、TLS 根证书、实际云登录与 5G 切换仍待设备验收。

## Consequences

鸿蒙继承共享云协议及退避修复，但仍承担 N-API、密钥封装和 ARM64 构建维护。前台通知可独立于业务页面接收；Huawei Push Kit 后台提供端未接入，不能把前台订阅当锁屏推送。完整差异和本轮交付证据见[0603 Test 清单](../../../../docs/mobile-parity-test-0603.md)。
