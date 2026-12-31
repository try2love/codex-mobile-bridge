import { common } from '@kit.AbilityKit';
import { preferences } from '@kit.ArkData';

export class NativePreferences {
  private prefs: preferences.Preferences | undefined = undefined;
  async init(context: common.Context): Promise<void> {
    this.prefs = await preferences.getPreferences(context, 'bridge_phone_settings');
  }
  static displayKey(key: string): boolean {
    return typeof key === 'string' && (['appearance', 'composer-preferences', 'bridge-reading:automatic',
      'bridge-reading:rate'].includes(key) || key.length <= 768 &&
      (key.startsWith('bridge-suggestion:[') || key.startsWith('bridge-suggestion-defaults:[') ||
        key.startsWith('bridge-reading:voices:[')));
  }
  read(key: string, scope: string = ''): string {
    if ((!NativePreferences.displayKey(key) && !['theme', 'language'].includes(key)) || !this.prefs) { return ''; }
    if (NativePreferences.displayKey(key)) {
      if (!scope) { return ''; }
      key = 'display:' + scope + ':' + key;
    }
    return this.prefs.getSync(key, '') as string;
  }
  async save(key: string, value: string, scope: string = ''): Promise<void> {
    if (!this.prefs || (!NativePreferences.displayKey(key) && !['theme', 'language'].includes(key)) || value.length > 65536) {
      throw new Error('无法保存设置');
    }
    if (NativePreferences.displayKey(key)) {
      if (!scope) { throw new Error('请先验证电脑身份'); }
      key = 'display:' + scope + ':' + key;
    }
    // Legacy global bytes are retained, but cannot be attributed to a gateway.
    // The server's display-preferences contract restores the verified setting.
    this.prefs.putSync(key, value); await this.prefs.flush();
  }
}
