# HarmonyOS 安装

Release 提供两个文件：

- `HarmonyOS-unsigned.hap`：已编译的未签名应用包。
- `HarmonyOS-source.zip`：包含工程、共享网页资源、Rust/VNT 云库源码、生成脚本和许可文件的源码包。

未签名 HAP 不能直接安装到真机。请使用自己的华为开发者账号和设备签名；调试描述文件必须包含目标设备。安装规则见[华为官方说明](https://developer.huawei.com/consumer/cn/doc/App/agc-help-releasefaq-0000001110342644/)。

## 使用源码安装

1. 解压源码 ZIP 到不含中文的路径。安装支持 `6.0.1(21)` SDK 的 DevEco Studio，并准备 Python 3.9 或更高版本。
2. 在解压后的根目录运行 `python3 -B scripts/prepare-harmony.py`，生成共享网页与离线阅读资源。Windows 可将 `python3` 换为 `python`。
3. 按 [构建说明](README.md#构建) 使用已有 Rust OHOS 标准库和 native SDK 构建云库，设置 `CMB_CLOUD_LIBRARY`；用 DevEco Studio 打开 `mobile/harmony`，完成依赖同步。
4. 连接并解锁鸿蒙设备，按 IDE 的提示启用设备调试。在工程签名设置中登录自己的开发者账号，为该设备生成或选择签名与描述文件。
5. 选择 `entry/default` 和目标设备，运行应用。应用打开后，扫码或填写原网关地址并登录。

也可以按 DevEco 的签名工具说明，对 Release 中的未签名 HAP 使用自己的证书和描述文件签名后安装；不要使用他人提供的私钥。

## 覆盖升级

保留同一个 bundle ID `io.github.try2love.codexbridge.harmony.experimental`、同一签名身份和相应描述文件，覆盖安装新版本。不要先卸载旧应用；卸载会删除应用内保存的电脑地址和离线记录。签名不匹配时，请先核对原签名，不要通过清空数据来处理。

## 命令行构建

已有官方 Command Line Tools、SDK 和 JDK 的环境可在本仓库的 Git 检出根目录执行（源码 ZIP 使用上面的 DevEco 方式）：

```sh
python3 -B scripts/build-mobile-harmony.py \
  --tools /path/to/command-line-tools \
  --work-dir /path/to/ascii-build-directory \
  --output-dir dist/mobile-preview
```

运行前设置 `JAVA_HOME`，准备 Rust 的 `aarch64-unknown-linux-ohos` 标准库；或通过 `--cloud-library /path/to/libcmb_cloud.a` 复用匹配的 ARM64 OHOS 静态库。此脚本不安装 SDK、不配置开发者账号、不生成签名，构建未签名 Release HAP，并核对版本、原生云库与网页资源。工作目录的完整路径必须不含中文。仅生成源码 ZIP 可使用 `--source-only`。

## English

The Release includes an unsigned HAP and a source ZIP containing the HarmonyOS project, shared web resources, build scripts and licenses. An unsigned HAP cannot be installed directly on a physical device. Sign it with your own developer identity and a profile that covers your device; see [Huawei's installation requirements](https://developer.huawei.com/consumer/cn/doc/App/agc-help-releasefaq-0000001110342644/).

Extract the source to an ASCII-only path. Run `python3 -B scripts/prepare-harmony.py` from its root, open `mobile/harmony` in DevEco Studio with SDK `6.0.1(21)`, build the Rust OHOS cloud library as described in README.md, set `CMB_CLOUD_LIBRARY`, sync dependencies, configure your device signing, then run `entry/default` on the connected device. Python 3.9 or later is required; Windows users can use `python`.

For upgrades, retain the bundle ID and signing identity and install over the existing app. Do not uninstall first: uninstalling removes saved addresses and offline records. Run the command above from a Git checkout to build an unsigned Release HAP with an existing toolchain; it never installs an SDK or creates signing credentials.

独立 0603 Test 使用 `io.github.try2love.codexbridge.harmony.reviewtest`，不覆盖 experimental；其限制与验收见 [Test 清单](../../docs/mobile-parity-test-0603.md)。

0604 Test 继续使用 reviewtest 身份，构建号 121，可用同一签名覆盖先前 Test；不要卸载以保留记录。应用内更新使用官方 `updateManager`，需该应用身份已有合适的应用市场分发版本。当前本地未签名包不会冒充正式版更新；签名和分发未配置时按上述方式签名安装。
