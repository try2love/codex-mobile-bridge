import { bundleManager } from '@kit.AbilityKit';
import { deviceInfo } from '@kit.BasicServicesKit';

export class MobileIdentity {
  static version(): string { return bundleManager.getBundleInfoForSelfSync(bundleManager.BundleFlag.GET_BUNDLE_INFO_DEFAULT).versionName; }
  static model(): string {
    const model = deviceInfo.marketName?.trim() || deviceInfo.productModel.trim();
    const brand = deviceInfo.brand.trim();
    return model.toLowerCase().startsWith(brand.toLowerCase()) ? model : (brand + ' ' + model).trim();
  }
  static userAgent(): string {
    const info = bundleManager.getBundleInfoForSelfSync(bundleManager.BundleFlag.GET_BUNDLE_INFO_DEFAULT);
    return 'BridgeMobile/' + info.versionName + '-HarmonyOS BridgeBuild/' + info.versionCode +
      ' BridgeModel/' + encodeURIComponent(deviceInfo.productModel) + ' BridgeOS/' + encodeURIComponent(deviceInfo.displayVersion);
  }
}
