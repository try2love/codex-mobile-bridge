import { common, bundleManager } from '@kit.AbilityKit';
import { updateManager } from '@kit.AppGalleryKit';
import { preferences } from '@kit.ArkData';
import { ArchiveObject } from './OfflineArchive';

export class ReleaseNotice {
  version: string;
  notes: string;
  constructor(version: string, notes: string) { this.version = version; this.notes = notes; }
  page(): string { return 'https://github.com/try2love/codex-mobile-bridge/releases/tag/v' + this.version; }
}

/** Public release hints never authorize installing an unsigned HAP. */
export class MobileUpdateNotice {
  private prefs: preferences.Preferences | null = null;
  private current: string;
  constructor(current: string) { this.current = current; }
  async init(context: common.Context): Promise<void> { this.prefs = await preferences.getPreferences(context, 'bridge_app_updates'); }
  private channel(): string { return this.current.split('-')[1]?.split('.')[0] || 'stable'; }
  enabled(): boolean { return this.prefs?.getSync('enabled', true) !== false; }
  async enable(value: boolean): Promise<void> { this.prefs?.putSync('enabled', value); await this.prefs?.flush(); }
  static select(snapshot: ArchiveObject, current: string): ReleaseNotice | null {
    if (snapshot?.['schema'] !== 1) { return null; }
    const platforms = snapshot['platforms'] as ArchiveObject;
    const rows = (snapshot['platform'] === 'HarmonyOS' ? snapshot['releases'] : platforms?.['HarmonyOS']) as ArchiveObject[];
    if (!Array.isArray(rows) || rows.length > 2) { return null; }
    let latest: ReleaseNotice | null = null;
    for (const row of rows) {
      if (!row || typeof row['version'] !== 'string' || (row['version'] as string).length > 80 ||
        !MobileUpdate.newer(current, row['version'] as string) || (!current.includes('-') && row['prerelease'] !== false) ||
        !Number.isSafeInteger(row['size']) || (row['size'] as number) <= 0 || (row['size'] as number) > 512 * 1024 * 1024 ||
        typeof row['sha256'] !== 'string' || !/^[a-f0-9]{64}$/.test(row['sha256'] as string)) { continue; }
      if (!latest || MobileUpdate.newer(latest.version, row['version'] as string)) {
        latest = new ReleaseNotice(row['version'] as string, typeof row['notes'] === 'string' ? (row['notes'] as string).slice(0, 12000) : '');
      }
    }
    return latest;
  }
  async receive(snapshot: ArchiveObject): Promise<void> {
    if (!this.enabled()) { return; }
    const next = MobileUpdateNotice.select(snapshot, this.current), old = this.latest();
    if (!next || (old && MobileUpdate.newer(next.version, old.version))) { return; }
    this.prefs?.putSync('latest:' + this.channel(), JSON.stringify(next)); await this.prefs?.flush();
  }
  latest(): ReleaseNotice | null {
    try {
      const row = JSON.parse(this.prefs?.getSync('latest:' + this.channel(), '') as string) as ArchiveObject;
      return typeof row['version'] === 'string' && MobileUpdate.newer(this.current, row['version'] as string) ?
        new ReleaseNotice(row['version'] as string, typeof row['notes'] === 'string' ? (row['notes'] as string).slice(0, 12000) : '') : null;
    } catch { return null; }
  }
  pending(): ReleaseNotice | null {
    const row = this.latest(), channel = this.channel();
    return this.enabled() && row && this.prefs?.getSync('shown:' + channel, '') !== row.version &&
      this.prefs?.getSync('skip:' + channel, '') !== row.version ? row : null;
  }
  async shown(row: ReleaseNotice): Promise<void> { this.prefs?.putSync('shown:' + this.channel(), row.version); await this.prefs?.flush(); }
  async skip(row: ReleaseNotice): Promise<void> { this.prefs?.putSync('skip:' + this.channel(), row.version); await this.shown(row); }
}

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
