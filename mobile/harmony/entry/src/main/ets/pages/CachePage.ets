import { OfflineArchive, ArchiveAccount } from '../services/OfflineArchive';
import { PhoneStyle, PhoneHeader, PhoneAction, PhoneField, PhoneToggle, PhoneSection } from '../components/PhoneUi';

/** Clear selected cached turns, retaining credentials, composer drafts and queued sends. */
@Component
export struct CachePage {
  archive: OfflineArchive | null = null;
  accounts: ArchiveAccount[] = [];
  initial: number = 0;
  onClose: () => void = () => {};
  onCleared: () => void = () => {};
  @StorageLink('phoneDark') dark: boolean = false;
  @StorageLink('phoneLanguage') language: string = 'zh';
  @State selected: number[] = [];
  @State allDates: boolean = true;
  @State start: string = '';
  @State end: string = '';
  @State busy: boolean = false;
  @State error: string = '';
  aboutToAppear(): void { this.selected = this.initial ? [this.initial] : []; }
  private L(value: string): string { return PhoneStyle.text(value, this.language); }
  private day(value: string): Date {
    if (!/^\d{4}-\d{2}-\d{2}$/.test(value)) { throw new Error('请输入 YYYY-MM-DD 格式的日期'); }
    const parts = value.split('-').map(value => Number(value));
    const year = parts[0], month = parts[1], day = parts[2], result = new Date(year, month - 1, day);
    if (result.getFullYear() !== year || result.getMonth() !== month - 1 || result.getDate() !== day) { throw new Error('日期无效'); }
    return result;
  }
  private async clear(): Promise<void> {
    if (!this.archive || this.busy || !this.selected.length) { return; }
    this.error = '';
    try {
      let start = 0, end = Number.MAX_SAFE_INTEGER;
      if (!this.allDates) {
        start = this.day(this.start).getTime(); const last = this.day(this.end);
        if (last.getTime() < start) { throw new Error('结束日期不能早于开始日期'); }
        last.setDate(last.getDate() + 1); end = last.getTime();
      }
      const selected = this.accounts.filter(row => this.selected.includes(row.id));
      const answer = await this.getUIContext().getPromptAction().showDialog({ title: this.L('清除离线缓存？'),
        message: selected.map(row => row.name).join('\n') + '\n\n' + this.L(this.allDates ? '全部日期' : '选择日期范围') +
          (this.allDates ? '' : '\n' + this.start + ' – ' + this.end) + '\n\n' + this.L('移除选定日期的本机聊天缓存，保留登录绑定、草稿和待发送内容。'),
        buttons: [{ text: this.L('取消'), color: PhoneStyle.color('muted', this.dark) }, { text: this.L('清除'), color: PhoneStyle.color('danger', this.dark) }] });
      if (answer.index !== 1) { return; }
      this.busy = true;
      for (const account of selected) { await this.archive.serial(async () => { await this.archive!.clear(account, start, end); return null; }); }
      this.onCleared(); this.onClose();
    } catch (error) { this.error = (error as Error).message; }
    finally { this.busy = false; }
  }
  build() {
    Column() {
      PhoneHeader({ title: '清除离线缓存', close: () => { if (!this.busy) { this.onClose(); } } })
      Scroll() {
        Column({ space: 16 }) {
          Column() {
            PhoneSection({ label: '选择电脑' })
            if (!this.accounts.length) { Text(this.L('没有可清除的离线缓存')).fontSize(15).padding(20).fontColor(PhoneStyle.color('muted', this.dark)) }
            ForEach(this.accounts, (account: ArchiveAccount) => {
              PhoneToggle({ label: account.name, checked: this.selected.includes(account.id), available: !this.busy,
                change: value => { this.selected = value ? [...this.selected.filter(id => id !== account.id), account.id] : this.selected.filter(id => id !== account.id); } })
            }, (account: ArchiveAccount) => String(account.id))
          }.borderRadius(12).clip(true)
          Column() {
            PhoneSection({ label: '按原始提问日期清除' })
            PhoneToggle({ label: '全部日期', checked: this.allDates, available: !this.busy, change: value => { this.getUIContext().animateTo({ duration: 180 }, () => { this.allDates = value; }); } })
            if (!this.allDates) {
              PhoneField({ label: '开始日期', value: this.start, placeholder: 'YYYY-MM-DD', available: !this.busy, change: value => { this.start = value; } }).transition(TransitionEffect.OPACITY)
              PhoneField({ label: '结束日期', value: this.end, placeholder: 'YYYY-MM-DD', available: !this.busy, change: value => { this.end = value; } }).transition(TransitionEffect.OPACITY)
            }
          }.borderRadius(12).clip(true)
          if (this.error) { Text(this.L(this.error)).fontColor(PhoneStyle.color('danger', this.dark)).fontSize(14) }
          PhoneAction({ label: this.busy ? '正在释放空间…' : '清除', danger: true, available: !this.busy && this.selected.length > 0, action: () => { this.clear(); } })
        }.padding(20).width('100%').constraintSize({ maxWidth: 680 })
      }.layoutWeight(1).width('100%').align(Alignment.Top)
    }.width('100%').height('100%').backgroundColor(PhoneStyle.color('page', this.dark)).transition(TransitionEffect.OPACITY)
  }
}
