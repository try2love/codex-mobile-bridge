import { common, bundleManager } from '@kit.AbilityKit';
import { updateManager } from '@kit.AppGalleryKit';

export class UpdateState {
  phase: string = 'idle';
  version: string = '';
  message: string = '';
}

/** User initiated, current-bundle updates. Store service owns package signatures and installation. */
export class MobileUpdate {
  state: UpdateState = new UpdateState();
  private generation: number = 0;
  private changed: (state: UpdateState) => void;
  constructor(changed: (state: UpdateState) => void) { this.changed = changed; }
  cancel(): void { this.generation++; this.state = new UpdateState(); this.changed(this.state); }
  // Same version ordering and stable/pre-release boundary as Android MobileRelease.
  static parts(value: string): number[] | null {
    const match = /^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-(alpha|beta|preview|rc)\.(0|[1-9][0-9]*))?$/.exec(value);
    if (!match) { return null; }
    const values = [Number(match[1]), Number(match[2]), Number(match[3]), match[4] ? ['alpha', 'beta', 'preview', 'rc'].indexOf(match[4]) : 4, Number(match[5] || 0)];
    return values.every(value => Number.isSafeInteger(value)) ? values : null;
  }
  static newer(current: string, next: string): boolean {
    const a = MobileUpdate.parts(current), b = MobileUpdate.parts(next);
    if (!a || !b || (!current.includes('-') && next.includes('-'))) { return false; }
    for (let i = 0; i < a.length; i++) { if (a[i] !== b[i]) { return b[i] > a[i]; } } return false;
  }
  async check(context: common.UIAbilityContext, current: () => boolean): Promise<void> {
    if (this.state.phase === 'checking' || this.state.phase === 'opening') { return; }
    const generation = ++this.generation;
    this.state = new UpdateState(); this.state.phase = 'checking'; this.state.message = '正在检查更新…'; this.changed(this.state);
    try {
      const installed = bundleManager.getBundleInfoForSelfSync(bundleManager.BundleFlag.GET_BUNDLE_INFO_DEFAULT);
      const result = await updateManager.checkAppUpdate(context);
      if (generation !== this.generation || !current()) { return; }
      if (result.updateAvailable === updateManager.UpdateAvailableCode.LATER_VERSION_EXIST &&
        (!result.versionName || MobileUpdate.newer(installed.versionName, result.versionName)) &&
        (result.versionCode === undefined || result.versionCode > installed.versionCode)) {
        this.state.phase = 'available'; this.state.version = result.versionName || '';
        this.state.message = this.state.version ? '发现新版本 ' + this.state.version : '发现可用更新';
      } else {
        this.state.phase = 'unavailable'; this.state.message = '应用市场未提供适用于当前应用的更新';
      }
    } catch { if (generation !== this.generation || !current()) { return; } this.state.phase = 'failed'; this.state.message = '暂时无法检查更新，请检查网络和应用市场后重试'; }
    this.changed(this.state);
  }
  async install(context: common.UIAbilityContext, current: () => boolean): Promise<void> {
    if (this.state.phase !== 'available' || !current()) { return; }
    const generation = ++this.generation; this.state.phase = 'opening'; this.changed(this.state);
    try {
      const result = await updateManager.showUpdateDialog(context);
      if (generation !== this.generation || !current()) { return; }
      this.state.phase = 'available';
      this.state.message = result === updateManager.ShowUpdateResultCode.SHOW_DIALOG_SUCCESS ? '请在系统升级窗口确认；安装完成后重新打开应用' : '未能打开升级窗口，请重试';
    } catch { if (generation !== this.generation || !current()) { return; } this.state.phase = 'available'; this.state.message = '未能打开升级窗口，请重试'; }
    this.changed(this.state);
  }
}
