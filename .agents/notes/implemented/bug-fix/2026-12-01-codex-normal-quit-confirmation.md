# Agent Note: Codex 任务状态不可读时的绑定目标正常退出确认

Status: implemented

## 问题

Windows 的正常退出因“无法读取 Codex 桌面和 SSH 会话”被拒绝，原返回只保留统一错误，无法区分本机索引、SSH 来源或核验期限。旧 3010 调用没有保存异常 cause，不能事后断言那一次的精确底层异常。当前同源只读复核证明本机索引读取正常，而登记 SSH 主机的元数据调用超时；在绑定网关关键环境后仍失败，独立 TCP 连接在认证前超时。这是已复现的充分原因，不是原 3010 traceback 的替代品。

持久主机登记没有“本次 App 全范围已断连”的语义，当前 IPC 也没有可替代它的完整 App/SSH 活跃清单，因此不能跳过该来源后宣称所有任务空闲。用户明确允许在展示具体缺口后，再次确认正常退出，仍阻止已知运行、审批和未知写入。

## 决策

首次正常退出仍执行原任务审计。仅 `TaskStateUnavailable` 可产生本次失败操作的确认；健康空闲直接完成，`TaskAuditIncomplete`、已知忙碌、待审批、queued/unknown 写入和不明确进程身份继续拒绝。错误区分本机索引与登记 SSH 来源，保留原异常 cause，但 UI 只呈现已配置的主机名称和固定原因，不返回命令输出、异常原文或凭据。发现远端读取缺口后仍完成可用来源的 owner 核验，使已知忙碌优先。

`quit_confirmation.py` 复用 Claude 已有的短时内存确认语义：随机 token 五分钟有效，绑定本次原因、App 可执行文件、原生进程出生身份、共享 runtime generation、config/auth 摘要以及该客户端安装和启用状态。无关客户端设置、诊断心跳与 `_changing` epoch 不参与指纹。client settings 沿用 UTF-8 BOM 兼容读取。取消撤销 token；确认先消费，再重新核验任务、目标与配置，任何变化均要求重新开始。未签发的裸确认、重放、过期以及另一个网关的 token 无效。

原生调用前，在同 home 的 `initialization_lock` 中写入私有 `normal-quit.json`：Windows 位于 `bridge-desktop-runtime/records/`，macOS/Linux 位于 `bridge-desktop-runtime/`。复用现有 owner、symlink/reparse、原子 JSON 写入约束。记录只有 version、submitted phase 和目标进程身份；包含已验证 active record 中的 App、host、dispatcher、adapter、supervisor、runtime。派发失败或结果未知也不删除，原 App 消失但旧 writer 仍活着时继续拒绝。只有原代进程完整退出或已证明为新代，后续新操作才能继续。已完成的正常退出保持该记录作为事实，不把它当永久许可。

重新初始化入口在相同共享锁首行检查该记录，早于 preparation、stop、configure 和 start，避免已有未知退出通过另一网关的初始化再次发送。旧客户端正常退出路径也检查已有记录。`release_takeover` 只处理普通启动登记，保留此记录原字节；备份与部署保全不得把它归为可丢弃诊断。未新增通用账本，也不改聊天写入回执。

共享 ClientLifecycle 先取得失败原因，再显示确认和取消；桌面直连、Web 与手机内嵌 Web 使用同一流程，只有真实完成结果才停用客户端。`quitConfirmationSupported` 必须由对应客户端行显式声明，才发送 prepare/token/cancel 字段；新版手机 Web 连接旧网关时保留原协议，不因 400 或未知返回自动重试。HTTP 仍经过既有认证和 CSRF。新模块由本地 manager/accounts 静态导入供冻结打包使用，不属于 SSH 注入源码资源。

## 备选方案

跳过不可达 SSH 可减少阻塞，但不能证明其没有 App-owned 任务；延长超时不能修复认证前 TCP 不可达。沿用裸 `acknowledgeUnavailable` 最简单，却无法绑定失败操作、当前目标或一次使用，因此仅保留其旧恢复范围。只保存内存 token 能避免本进程重放，但换网关或重启会丢失已派发事实，所以增加最小共享退出记录。强制结束进程与全局快捷键不满足正常保存、准确目标和用户授权范围，未采用。

## 验证

定向红绿覆盖来源诊断、UTF-8 BOM 和初始化绕过：初始化旧实现会在已有 submitted 同代记录下完成第二次 stop，新实现在任何生命周期副作用前拒绝。后端覆盖正常空闲、失败后确认、取消、过期/重复/未签发 token、身份/config/auth 漂移、原因变化、最终检查期间新增未知写入、已知 busy/审批和核验不完整，以及 native 返回未知后不签发新的确认。共享锁竞争、两个管理器和全新 Python 进程读取同一回执均有隔离覆盖；新进程用测试进程的真实出生身份核验存活，不停止该进程或打开 App。

浏览器使用生产桌面/Web 控制器和共享 dialog，通过独立 loopback HTTP 夹具验证取消、确认、保持开关和旧网关兼容，Chromium/WebKit 各宽窄屏共 8 项通过；另有真实 GatewayServer 的新字段认证、CSRF 和参数转交测试。窄屏截图及带执行前后输入摘要的最终日志收据位于 `.tmp/windows-normal-quit-20261201/`。浏览器 HTTP 的业务响应为隔离夹具，原生任务/退出由后端测试替身覆盖，本轮没有操作真实 App 或模型任务，不把这些结果称为真实 Windows 正常退出验收。

## 影响

用户可对明确展示的读取缺口作一次正常退出决定；代价是仍可能中断无法核验的任务，所以必须再次确认。已知任务与身份保护、签名和 owner 检查保持原边界，未解决外部 SSH 的网络不可达。未知原生结果会持续阻止同代重发，即使原生 helper 实际尚未完成派发，也需要在电脑端核对原代退出；不能自动删除回执或将未知转为空闲。3011 冻结包和运行实例不变，本改动另行构建验收。

## 相关记录审计

- [核验不可用时明确初始化](2026-11-12-desktop-initialization-confirmed-retry.md)：部分重叠，保留初始化原契约；本篇新增普通退出的一次性授权及初始化防重放，普通退出仍不接受 `TaskAuditIncomplete`。
- [Windows 惰性 File 菜单](2026-11-20-windows-codex-lazy-file-menu.md)：部分重叠，原生菜单、身份与一次派发不变；本篇处理调用前授权和跨网关持久防重放。
- 检索命中的 CLI 恢复、其他 provider 退出、SSH 展示退避和共享运行时方案职责不同，没有替代其决定，也没有完全吸收或废弃的提案。

停用 SSH 连接后，客户端列表可能仍显示上一次任务核验的失败原因。新的失败记录保留主机身份，旧记录仅在显示名能唯一匹配时处理。显示状态按当前账号启用的主机过滤，保留原操作记录，不放宽退出前的任务检查。
