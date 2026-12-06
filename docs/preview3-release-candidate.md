# Preview 3 原始本地候选记录

版本：2.2.3-preview.3；移动端构建号：122；iOS 显示版本：2.2.3。

以下记录描述 `try2love/mobile-parity-0602` 在提交 `63c22c03` 前的本地候选，不是最终发布包的验收结论。发布修订在独立的 `try2love/release-v2.2.3-preview.3` 分支完成，以对应 GitHub CI、成品升级回滚与云兼容结果为准。Android 使用本机持久签名，其余发布包在 GitHub 构建。原始本地产物目录为 `dist/preview3-release/`。

## 本地交付

| 文件 | 大小 |
| --- | ---: |
| Codex-Mobile-Bridge-2.2.3-preview.3-Android.apk | 14.41 MiB |
| Codex-Mobile-Bridge-2.2.3-preview.3-HarmonyOS-source.zip | 6.62 MiB |
| Codex-Mobile-Bridge-2.2.3-preview.3-HarmonyOS-unsigned.hap | 31.30 MiB |
| Codex-Mobile-Bridge-2.2.3-preview.3-iOS-source.zip | 6.62 MiB |
| Codex-Mobile-Bridge-2.2.3-preview.3-macOS-arm64.zip | 173.97 MiB |

Android 使用既有 previewchannel 发布身份和签名，保留 Android 已验收的功能代码；HAP 是 Release 未签名包。macOS ARM64 ZIP 使用既有 ad-hoc 签名和组件发布身份校验，未公证。iOS 此次只交付 Release 源码包。

## 发布构建变化

- 网关与共享手机 Rust 使用 Release、thin LTO，剥离静态符号和调试信息；Android JNI 与 Java 使用相应发布选项。
- 鸿蒙原生模块只导出 N-API 注册入口，内部 Rust/C++ 接口继续静态链接，构造器与必要动态依赖保留；最终模块没有 .debug_*、.symtab 或 .strtab。
- iOS 主应用与两个扩展继承 Release 优化及符号剥离；正常错误处理与必要运行时信息保留。Test 专用诊断在发布身份下关闭。
- 移动端版本、可选 FCM 版本及发布工作流的版本门禁同步到 preview.3/build122；没有改变自部署与云连接策略。

鸿蒙 HAP 由前次 Debug Test 的91.68 MiB降至31.30 MiB，原生云库由77.76 MiB降至17.87 MiB。Android APK14.41 MiB。当前 HAP 的 ZIP 条目采用 SDK 的 STORE 格式，APK 的原生库与主要资源经过压缩，二者下载体积不能只按平台名称比较。

## 已验证

- 移动端与发布配置129项 Node 回归通过；鸿蒙及自部署换线79项 Node 回归通过。
- 源码打包、云通知、HTTP及连接生命周期27项 Python回归通过。
- APK签名、包名、版本和非debuggable状态；HAP身份、debug=false、原生导出、生成资源与完整性检查通过。
- macOS ZIP完整性、包内二维码依赖、嵌套签名、组件身份和网关版本核对通过；网关帮助入口、4个原生辅助程序自检和VNT无效输入拒绝共6项通过。
- 网关自有 Rust/Swift程序无DWARF和真实调试符号；保留动态链接需要的符号与Apple strip精确兼容标记。
- 正式桌面应用、独立Review Test、冻结Android的2775份源码及其APK未变；UI分支2577份跟踪文件及HEAD未变。

## 待验收

- iOS完整IPA：本机Xcode26.3的资源编译器要求模拟器SDK构建号23C57，已安装运行时为23C52；在Assets.xcassets阶段失败。未以Debug或去掉资源的Test方案替代发布包，未下载新SDK或更改全局开发工具。
- iOS/Harmony签名配置及真机安装、云登录、锁屏通知和Wi-Fi/蜂窝切换。APNs/Push Kit未配置；鸿蒙系统后台推送尚未接入，应用内更新需要对应AppGallery配置。源码/前台组件验证不代表这些能力已经验收。
- Windows、Linux、Intel macOS的本机打包未执行；本轮只做好对应源码及发布配置，未触发CI。完整发布附件集合与升级/回退验收尚未完成。

本地候选哈希见 `dist/preview3-release/SHA256SUMS.txt`，构建和审计证据见 `.tmp/preview3-release/`。这些哈希描述本次本机候选，不作为未来跨平台CI产物的预期哈希。
