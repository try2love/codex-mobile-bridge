# 原生云协议来源

本模块从已核验的 `feature/cloud-service` 提交 `9f1fb838b0ab1411db0873827925f4fee037b7c3` 恢复；原始端到端加密、登录、设备证明和多路复用来自 [Bridge Mobile v0.2.0](https://github.com/mc373906408/codex-mobile-bridge-app/tree/e9d29730a67045fb210533184c80a4ee36b4c05f/rust/src)，遵循同目录的 MIT 许可。

当前同账号目录、显式配对请求与扫码挑战校验按 [Bridge Mobile 的固定源码](https://github.com/mc373906408/codex-mobile-bridge-app/tree/334da8e6c13bb77aee00fdafae4ebd84350a26a2/rust/src/relay.rs) 对齐 `account_directory_v2` / `desktop_qr_v1`，并与本网关的 `cloud_connector.py` 配对字段核对。目录读取不创建请求；只有用户点击配对才发送 `/v1/mobile/pair`，扫码将完整指纹、绑定和随机挑战交回 Noise 通道。未知请求结果不自动重发。官方服务使用 `https://bridge.apijr.xyz`；原有自建配置保持其精确 HTTPS origin。

不使用上游 Flutter UI、聊天适配器或其 P2P 运行时。电脑目录与聊天仍由本网关和现有 Web 工作台提供。这里恢复的是原生 Noise 加密中继，既不是云账号 Web 的 HTTPS 代理，也不宣称已实现手机 P2P 加速。

## 构建与本地状态

使用项目现有的 Android SDK 或 Xcode，以及事先明确安装的 Rust 编译目标。App 内使用编译后的库，无需在手机安装 Rust 或 Flutter。`Cargo.lock` 固定编译输入；构建脚本不安装或升级工具链。

- Android ARM64 使用 `scripts/build-mobile-cloud-prototype.py android --ndk <NDK> --verifier-aar <AAR> --kotlin-jar <JAR> --output-dir <目录>` 生成 `android-libs`，再由普通 APK / FCM 构建入口打包。JNI 使用 Android 系统信任管理器。AAR 来自 [rustls 的固定 Maven 快照](https://github.com/rustls/rustls-platform-verifier/tree/1aa691352a5e0c215210dfc9a3c2f2078639dc91/android-release-support/maven/org/rustls/rustls-platform-verifier/0.2.0)，脚本校验其 SHA-256；NDK 使用 r27c。已有兼容的 Kotlin 标准库可复用。
- iOS 主 App 目标编译并链接同一模块的静态库。`ios-sim` 与 `ios` 目标分别生成模拟器和真机库，不把主 App 的云资源或凭据加入通知扩展。钥匙串与签名仍沿用当前 App 的身份。
- `BRIDGE_MOBILE_CLOUD_WORK` 与 `CARGO_TARGET_DIR` 可指定项目内构建缓存；`--output-dir` 指定库产物。没有目标标准库、NDK 或固定 AAR 时明确失败，不生成缺少原生能力的替代库。
- 云凭据由原生安全存储持有，按服务器规范 HTTPS origin 与已认证账号 ID 隔离。设备别名只属于该配置。退出保留安装密钥、别名和本地草稿，先关闭本机入口并清除可用会话凭据，再尝试远端注销；离线时不声称远端注销已确认。删除配置清除该配置的登记及本模块的草稿目录，不触及直连配置。
- 与桌面相同的公开 Web 资源清单在编译期组装。已配对且获准、用户选择电脑后才开启私有回环页面。API 与本地草稿请求需要当前页面的随机凭据，并继续经过桌面中继的逐次授权检查。离开工作台或退出关闭本机入口，旧页面凭据不转交新入口。
- 回环端口每次重新分配。草稿和已读标记持久保存于 App 私有目录，作用域绑定已核验的 origin、账号、电脑 ID 与控制公钥；同一电脑重新配对保留其草稿，另一账号或变更的电脑公钥不共享。原生离线档案使用由相同身份计算的稳定 `archiveOrigin`，网络请求仍访问当前回环端口。未知发送记录保留原有核对流程，不因重连而自动重放。
- 云工作台和直连共用账号页面、会话控件及桌面处理函数。每次请求仍须匹配已允许的设备、当前启用的 Agent 和所属配置；账号切换、API 接入及 SSH 重连由对应配置原有入口执行，保留原 owner/provider/auth/cwd。

原生库编译、源码回归和隔离通道测试不等于已登录真实账号的手机验收。终端 WebSocket、全部附件类型、云推送服务和手机 P2P 加速需分别验证，不能由本模块的构建成功推断。


## VNT 合并适配

本分支的业务传输直接依赖 `../../../native/bridge-vnt`，与桌面共享固定来源的应用通道。新连接通过 `/v1/transport/mobile/{binding}` 在线核验作用域，再在可靠流上运行既有 Noise 协议；控制 WebSocket 只处理授权变化。云暂时不可达不撤销已建立的直连，明确拒绝和本地关闭结束连接。没有 EasyTier 或旧业务中继回退，也没有通用本机端口转发。远程桌面服务保持默认关闭。

主机测试中的合成流覆盖通知和工作台复用、授权隔离和退出；真实直连、VNTS 与 TLS 由共享核心夹具验证。原生手机构建与真机网络仍需单独验收。
