# Agent Note: 云运行依赖随源码入口与构建验证

Status: implemented

## Problem

运行 Windows 源码网关的 Python 缺少已经声明的云依赖，出现 `cloud_dependencies_missing`；桌面解释器与安装依赖的解释器必须一致。

CI 同时覆盖 Python 3.9 与 3.13。同步创建 P2P 锁在 3.9 可能绑定不到工作线程的事件循环，`asyncio.timeout` 则尚不可用；Windows 子进程的停止回执也可能早于日志句柄释放，导致临时目录清理失败。

## Decision

源码说明要求先安装 Python requirements，再启动控制器，并说明 `CMB_PYTHON` 边界。构建在原生辅助编译或下载前检查云依赖 `noise.connection`、`aiohttp` 和 `keyring`，在上游既有模块采集之外显式收集 `noise`；发行包 `noiseprotocol` 的导入名是 `noise.connection`。工作流路径过滤覆盖全部 requirements，不以新增依赖版本掩盖环境缺包。检查范围遵循[云服务分支约束](../simplification/2026-11-16-cloud-only-fork-scope.md)。

云传输继续兼容 CI 中的 Python 3.9。P2P 锁在工作线程首次异步使用时创建，避免同步组装 Connector 时绑定不存在或错误的事件循环；云网页转发使用 `asyncio.wait_for` 保留到期取消与外部取消语义，不引入仅在 Python 3.11 起可用的 `asyncio.timeout`。超时释放本次请求，不重放网络写入。

网络设置回归只跟踪自己创建的网关子进程。收到协作停止回执后等待这些子进程退出，再清理临时目录；控制记录移除不代表 Windows 已释放继承的日志句柄。测试不忽略文件占用，也不修改真实网关的停止契约。

## Alternatives considered

- 提高 Python 最低版本可以继续使用新超时 API，但会放弃当前 CI 与源码安装声明的 3.9 支持；此处使用已有标准库兼容接口。
- 修改产品停止契约以等待所有退出资源能让调用方直接清理目录，但本次错误发生在夹具持有的子进程生命周期。测试等待自己创建的 `Popen` 即可，避免扩大真实进程停止行为。

## Consequences

缺包在构建早期可见，源码解释器的选择明确；冻结包和真实云互通仍需分别验收。依赖可导入不意味着已登录、启用中继或批准手机。

## Testing

2026-12-01 使用隔离 CPython 3.9.25 环境运行 `scripts/test-backend.py --source-only`：4,888 项测试通过，52 项依平台或原生编译条件跳过。40 项定向回归覆盖无当前事件循环时组装、异步锁竞争、请求截止与外部取消，以及网络设置启动/停止。Windows 文件锁释放仍需对应 GitHub runner 验证，macOS 源码回归不能代替它。

2026-11-01 在当时的 Python 3.12 安装 `aiohttp==3.13.3`、`noiseprotocol==0.3.1`、`keyring==25.6.0`，导入、Windows vault 后端初始化和 `pip check` 通过，检查未读写凭据。核对进程后使用实例令牌协作重启网关，HTTP 健康通过，状态由缺依赖变为无错误的 `disabled`，直连仍运行；未登录账号、启用中继或配对。

当时 24 项云 Python（含向量、隔离、通知与 3 项构建契约）、5 项资源布局和 1,322 项 Node 通过，无缺包跳过；固定临时密钥警告仅来自测试向量。未构建或发布包。那次仍存在的 `cloud_connector` 上层导入后来由[监听器组装](../architecture/2026-11-02-cloud-listener-injection.md)修复；旧失败记录不改成当时通过。
