import { common } from '@kit.AbilityKit';
import { fileIo as fs } from '@kit.CoreFileKit';
import { webview } from '@kit.ArkWeb';
import { PhoneStyle, PhoneHeader, PhoneAction, PhoneSection, PhoneDivider } from '../components/PhoneUi';

// Count only regular files in this application's sandbox. Never follow links or open a database.
@Component
export struct StoragePage {
  onClose: () => void = () => {};
  @StorageLink('phoneDark') dark: boolean = false;
  @StorageLink('phoneLanguage') language: string = 'zh';
  @State sizes: number[] = [];
  @State clearing: boolean = false;
  private controller: webview.WebviewController = new webview.WebviewController();
  private revision: number = 0;
  private timer: number = -1;
  private L(key: string): string { return PhoneStyle.text(key, this.language); }
  private c(key: string): string { return PhoneStyle.color(key, this.dark); }
  aboutToAppear(): void { this.measure(); }
  aboutToDisappear(): void { this.revision++; clearTimeout(this.timer); }

  private async bytes(path: string, revision: number, voices?: number[]): Promise<number> {
    let total = 0;
    for (const item of await fs.listFile(path)) {
      if (revision !== this.revision) { break; }
      const file = path + '/' + item;
      try {
        const stat = await fs.lstat(file);
        if (stat.isFile()) { total += stat.size; }
        else if (stat.isDirectory()) {
          const size = await this.bytes(file, revision);
          if (voices && item === 'voice-v1') { voices[0] = size; }
          else { total += size; }
        }
      } catch {} // Web caches can evict entries during enumeration.
    }
    return total;
  }
  private async measure(): Promise<void> {
    const revision = ++this.revision;
    const ctx = getContext(this) as common.UIAbilityContext;
    this.sizes = [];
    const result: number[] = [];
    const voices: number[] = [0];
    for (const path of [ctx.databaseDir, ctx.filesDir, ctx.preferencesDir, ctx.cacheDir]) {
      if (revision !== this.revision) { return; }
      try { result.push(await this.bytes(path, revision, path === ctx.filesDir ? voices : undefined)); }
      catch { result.push(-1); }
    }
    result.push(result[1] < 0 ? -1 : voices[0]);
    if (revision === this.revision) { this.sizes = result; }
  }
  private formatBytes(value: number): string {
    if (value < 0) { return '—'; }
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    let unit = 0;
    while (value >= 1024 && unit < units.length - 1) { value /= 1024; unit++; }
    return value.toFixed(unit ? 1 : 0) + ' ' + units[unit];
  }
  private async confirmClear(): Promise<void> {
    const result = await this.getUIContext().getPromptAction().showDialog({
      title: this.L('清理网页缓存'), message: this.L('下次打开网页时可能需要重新下载资源。保留登录、草稿和离线记录。'),
      buttons: [{ text: this.L('取消'), color: this.c('text') }, { text: this.L('清理'), color: this.c('accent') }]
    });
    if (result.index === 1) { this.clearing = true; }
  }
  private clearResources(): void {
    try {
      this.controller.removeCache(true);
      this.timer = setTimeout(() => { this.clearing = false; this.measure(); }, 500);
    } catch {
      this.clearing = false;
      this.getUIContext().getPromptAction().showToast({ message: this.L('无法清理网页缓存') });
    }
  }
  @Builder
  row(title: string, index: number) {
    Row({ space: 12 }) {
      Text(this.L(title)).layoutWeight(1).fontSize(15).fontColor(this.c('text'))
      Text(this.formatBytes(this.sizes[index])).fontSize(14).fontColor(this.c('muted'))
    }.padding(16).width('100%').backgroundColor(this.c('surface'))
  }
  build() {
    Column() {
      PhoneHeader({ title: '存储空间', close: this.onClose })
      Scroll() {
        Column({ space: 12 }) {
          if (!this.sizes.length) {
            Text(this.L('正在统计…')).fontColor(this.c('muted'))
          } else {
            PhoneSection({ label: '本机数据' })
            Column() {
              this.row('数据库', 0)
              PhoneDivider()
              this.row('应用文件', 1)
              PhoneDivider()
              this.row('朗读音色包', 4)
              PhoneDivider()
              this.row('设置', 2)
            }.borderRadius(12).clip(true)
            Column() { this.row('缓存', 3) }.borderRadius(12).clip(true)
            PhoneAction({ label: '清理网页缓存', plain: true, available: !this.clearing,
              action: () => { this.confirmClear().catch(() => {}); } })
          }
          if (this.clearing) {
            Web({ src: 'about:blank', controller: this.controller }).width(1).height(1)
              .onControllerAttached(() => { this.clearResources(); })
          }
        }.padding(20).width('100%').constraintSize({ maxWidth: 680 })
      }.layoutWeight(1).align(Alignment.Top)
    }.width('100%').height('100%').backgroundColor(this.c('page')).transition(TransitionEffect.OPACITY)
  }
}
