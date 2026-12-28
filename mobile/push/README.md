# 原生系统推送：本地开发接入

当前预览包没有配置 APNs、Firebase 或华为推送项目。未配置时，先在网关开启手机通知收件箱和目标聊天的提醒，登录后允许系统通知。每台电脑首次同步只记录起点。

- iOS 在“设置 → 通知”中打开“后台任务提醒”（默认关闭）。退到桌面时，直连可短暂等候新事件，云连接可短暂接收已有订阅的变更。系统可能随时挂起 App，之后由 [iOS 安排后台刷新](https://developer.apple.com/documentation/uikit/using-background-tasks-to-update-your-app)。补收优先提示待确认的会话。长时间锁屏需要及时提醒时，可在电脑网关配置 Bark 或 ntfy，通过对应的手机应用接收。
- 鸿蒙同时打开“任务通知”和“后台推送”。已连接的来源可在[系统允许的短时任务](https://developer.huawei.com/consumer/cn/doc/HarmonyOS-references/js-apis-resourceschedule-backgroundtaskmanager/)内收取首批未读通知。退到后台后没有持续订阅保证。
- Android 可使用已有的后台通知服务。撤销系统权限后不再尝试启动该服务。

以下配置用于厂商远程推送。没有对应的签名和凭据时，不能据本地通知或模拟器结果判断进程退出后的远程送达。

本地开发链路为：电脑网关 → APNs / FCM / Huawei Push Kit → 手机系统。平台私钥只放在电脑网关的私有数据目录，不能打包进手机 App、源码或公开安装包。公开产品的统一推送中转尚未部署；Android 国内厂商推送尚未接入，HarmonyOS 使用独立的 Push Kit 接口。

## 电脑网关

源代码运行环境安装本目录 requirements.txt。桌面打包尚未包含这些可选依赖。

在网关数据目录创建 `mobile-push.json`，权限应仅允许当前用户读取。只添加已配置的平台：

```json
{
  "apns": {
    "teamId": "YOUR_TEAM_ID",
    "keyId": "YOUR_KEY_ID",
    "keyFile": "/private/path/AuthKey.p8",
    "bundleId": "io.github.try2love.codexbridge.preview",
    "sandbox": true
  },
  "fcm": {
    "projectId": "your-firebase-project",
    "credentialsFile": "/private/path/firebase-service-account.json"
  },
  "huawei": {
    "credentialsFile": "/private/path/huawei-service-account.json",
    "category": "WORK",
    "testMessage": true
  }
}
```

网关必须开启密码保护、手机通知收件箱和相应聊天的提醒。手机经登录会话与 CSRF 校验注册设备；注册从当前事件位置开始，不推送历史。过期/撤销的登录停止推送；错误会重试，失效 Token 会清除。服务商接收请求不等于设备已显示通知。

配置文件中的字段出现仅表示已填写配置，并不证明凭据、依赖或投递成功。默认不连接任何外部推送服务。

## iOS

需要具备 Push Notifications 能力的 Apple 开发者签名。当前个人免费签名预览不能用于该验收。

1. 在 Apple 项目中配置 App ID、Push Notifications 和 APNs Token Key。
2. 为本地推送构建配置 `BridgePreview/Push.entitlements`，重新生成匹配的 provisioning profile。该文件默认使用开发环境；生产签名需要使用匹配的环境。
3. 在该构建的 Info.plist 中增加 Boolean `BridgePushEnabled=true`。默认预览不添加这个开关。
4. 配置电脑端 APNs 参数。直连登录、开启该电脑的通知来源后，在手机设置中打开“这台电脑的 Apple 推送”。网关确认登记后开关才会保留。开启聊天实时活动后单独注册 Activity Token。关闭推送或停用该来源时，请先直连原电脑，以撤销两种登记。
5. 只有已开启提醒、且网关正在跟踪的聊天会更新灵动岛：执行状态、等待确认或本轮结束。运行状态采用变化时更新及低频保鲜，App 重启后重新订阅已有活动 Token。平台会控制投递频率，仍需要真机验证，不承诺逐秒实时。

## Android

普通小体积预览保留无 SDK 的构建。`mobile/android-push` 为可选 FCM 构建工程，复用同一套界面与连接代码；没有 Firebase 配置时不启用自动初始化。

1. 为相同 applicationId 创建 Firebase Android App，把平台生成的 `google-services.json` 放入 `mobile/android-push/`。此文件已忽略，不提交。
2. 使用 Gradle 8.9、项目内 JDK17 和 Android SDK35 构建 `assembleDebug`。Firebase 插件和 SDK 会作为项目依赖下载。已使用独立的占位配置完成本地编译验证；该测试包不用于分发或真实推送。实际使用仍需自己的平台配置。
3. 电脑端配置同一项目的服务账号。手机需要可用的 Google Play services 和到 FCM 的网络连接。
4. 手机设置中启用系统后台推送。系统通知权限仍由用户确认。

该工程不代表国内厂商推送已支持。正式分发前需要分别完成 FCM 与目标厂商的真机验收。

## HarmonyOS

1. 在 AppGallery Connect 为实际 bundleName 创建 HarmonyOS 应用并开通 Push Kit，使用匹配的签名和 profile。实验安装身份与正式身份分别配置；不要把签名指纹写进代码。
2. 从华为 API Console 创建该项目的服务账号，将原始 JSON 保存在网关私有目录。使用同一项目的 `project_id`、`key_id`、`sub_account`、`private_key` 生成 PS256 JWT，调用 V3 固定 HTTPS 地址。`category` 必须与华为批准的实际场景相符；示例中的 `WORK` 不是权益申请的替代。调试保留 `testMessage=true`。
3. 源码网关需要本目录的可选推送依赖。`GET /api/mobile/push` 只有在华为配置文件和依赖存在时才报告 `huawei=true`；这仍不表示华为已接受凭据或通知已送达。
4. 手机设置开启“任务通知”和“后台推送”，登录并打开电脑。状态区分别显示签名未配置、华为未开通、网关未配置、注册失败或已注册。前台接收和连接补收独立工作，未配置不会阻塞首页。
5. 直连注册复用当前登录、身份校验和 CSRF。云服务通过已打开且验证过的工作台注册；只读通知通道不能写推送注册。尚未打开云电脑时仍可补收，不会借通知权限自动获取完整工作台权限。
6. 推送仅携带来源摘要、事件流和顺序号；点击后从当前已认证收件箱查找对应事件，验证仍保留的电脑/账号后才跳转。命令、正文、账号凭据和访问地址不交给华为。
7. Push Kit 与本地补收共用 `appMessageId`，使用系统的 24 小时跨渠道去重。前台推送不另弹系统通知，由现有收件箱呈现。它不抑制补收或提前推进游标。
8. 关闭后台推送、停用任务/来源提醒或移除电脑时注销系统 Token。注销与在途注册串行；网络失败保留“关闭待同步”状态，重启或点击状态重试。Token 为本 App 共用，因此来源变动后其他来源会重新注册；云来源需重新打开工作台。关闭任务提醒不会修改原绑定或草稿。

目前没有华为项目、服务账号或合适签名，尚未验证真实锁屏、进程退出后的远程送达。更新提醒继续使用现有连接补收；不将版本提示宣称为已接入 Huawei 后台推送。正式发布还需统一推送服务或受控自托管方案，不能向所有网关用户分发项目私钥。

参考：[服务账号鉴权](https://developer.huawei.com/consumer/en/doc/HarmonyOS-Guides/push-jwt-token/)、[通知参数与跨渠道去重](https://developer.huawei.com/consumer/en/doc/harmonyos-references/push-scenariozed-api-request-param/)、[响应码](https://developer.huawei.com/consumer/en/doc/harmonyos-references/push-scenariozed-api-response/)。

## 验收

- 前台、切后台、锁屏、恢复网络分别触发隔离任务事件；检查到达、点击目标、重复投递。
- 验证账号/设备移除、登录撤销后停止通知。
- 清空通知只影响本机当前电脑的收件箱显示；新事件正常出现。
- 灵动岛的完成事件结束活动，过期时保留最后已知状态与时间。

当前已实现网关注册/分发与客户端接入代码；没有平台账号和凭据，尚未完成真实后台推送验收。
