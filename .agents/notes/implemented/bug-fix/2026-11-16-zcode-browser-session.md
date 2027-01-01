# Agent Note: 官方网页登录结果按结构兼容

Status: implemented

## 问题

#174 对应官方页面的登录成功结果已改为 oauth:browser_session，并增加中国区 zai_cn。原捕获只读旧键、只接受 zai 与 bigmodel，即使弹窗授权成功也不会保存新结果。

## 决策

只读取官方 4.2.0 主登录记录 `oauth:browser_session` 的 `version:1`、provider、revision、userInfo 和 zcodeJwtToken；按当前字段能力判断，不根据产品版本猜测兼容关系。旧键、缺字段、旧版本和损坏记录均保持等待，禁止回退到遗留账号。中国区 provider 沿用当前加密保存、恢复和中继 JWT 链路。

## 备选方案

同时搜索多个键并取第一个 token 容易把旧账号重新接入。仅追加 provider 枚举不能解决新存储结构。直接导入系统浏览器 Cookie 或 token 没有必要，均不采用。

## 影响

既有当前 Rust 加密文件继续兼容；无新增明文持久化，不改原 App 的账号。授权代际、目标链接、窗口存活、顶层返回 URL 与文件身份核验继续阻止迟到的保存。旧 Electron/Python 登录 key 不再作为 live protocol 输入。此提交不等同于完成真实账号授权验收。

## 测试

当前控制器、Rust ZCode 链接和原版 UI bridge 定向用例通过，覆盖三个 provider 的当前 session 保存与恢复、旧 key/旧版本拒绝、损坏/未完成/未知 provider/空 token 不回退，以及返回 URL、来源和 capability 边界。Windows、Linux 和 Mac 原生夹具另核对当前 session 捕获、保存、忘记和远端命令拒绝，使用合成账号，不调用真实账号或真实 Relay。

## 相关资料

- [官方当前页面实现](https://zcode.z.ai/remote/v4/4.2.0/assets/index-D5v_E3N1.js)
- [弹窗修复](2026-11-16-zcode-login-popups.md)
