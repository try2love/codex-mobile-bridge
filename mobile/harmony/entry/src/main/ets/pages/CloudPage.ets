import { scanBarcode, scanCore } from '@kit.ScanKit';
import { common } from '@kit.AbilityKit';
import { CloudAccount, CloudDevice, CloudProfile } from '../services/CloudAccount';
import { ArchiveObject } from '../services/OfflineArchive';
import { HomeDirectory } from '../services/HomeDirectory';
import { PhoneStyle, PhoneIcon, PhoneIconButton, PhoneHeader, PhoneAction, PhoneRow, PhoneToggle, PhoneField } from '../components/PhoneUi';

interface DialogResult { index: number; }
interface DialogButton { text: string; color: string; }

@Component
export struct CloudPage {
  cloud: CloudAccount = new CloudAccount();
  onOpen: (device: CloudDevice) => void = () => {};
  onChanged: (profile: string, operation: string, binding?: string) => void = () => {};
  onClose: () => void = () => {};
  selected: string = '';
  initialRename: CloudDevice | null = null;
  @State selectedProfile: string = '';
  @StorageLink('phoneDark') dark: boolean = false;
  @StorageLink('phoneLanguage') language: string = 'zh';
  private revision: number = 0;
  private c(name: string): string { return PhoneStyle.color(name, this.dark); }
  private L(value: string): string { return PhoneStyle.text(value, this.language); }
  private animate(action: () => void): void { this.getUIContext().animateTo({ duration: 180 }, action); }
  private back = (): void => {
    if (this.busy) { return; }
    this.animate(() => {
      if (this.pairBinding) { this.pairBinding = ''; this.code = ''; }
      else if (this.renameDevice) { this.renameDevice = null; }
      else if (this.adding) { this.adding = false; this.password = ''; this.replace = ''; }
      else if (this.selectedProfile) { this.selectedProfile = ''; }
      else { this.onClose(); }
    });
  };
  @State profiles: CloudProfile[] = [];
  @State devices: CloudDevice[] = [];
  @State busy: boolean = false;
  @State error: string = '';
  @State custom: boolean = false;
  @State server: string = '';
  @State login: string = '';
  @State password: string = '';
  @State replace: string = '';
  @State pairProfile: string = '';
  @State pairBinding: string = '';
  @State code: string = '';
  @State safety: string = '';
  @State hideUnpaired: boolean = true;
  @State renameDevice: CloudDevice | null = null;
  @State alias: string = '';
  @State adding: boolean = false;

  aboutToAppear(): void {
    const saved = this.cloud.directory(); this.devices = saved['devices'] as CloudDevice[] || []; this.profiles = saved['profiles'] as CloudProfile[] || [];
    this.selectedProfile = this.selected; this.renameDevice = this.initialRename; this.alias = this.initialRename?.name || this.initialRename?.gateway.name || ''; this.hideUnpaired = this.cloud.hideUnpaired();
    (getContext(this) as common.UIAbilityContext).eventHub.on('bridge-cloud-back', this.back); this.refresh();
  }
  aboutToDisappear(): void { this.revision++; this.password = ''; this.code = ''; (getContext(this) as common.UIAbilityContext).eventHub.off('bridge-cloud-back', this.back); }
  private async scanPair(): Promise<void> {
    try {
      const result = await scanBarcode.startScanForResult(getContext(this) as common.UIAbilityContext, { scanTypes: [scanCore.ScanType.QR_CODE], enableMultiMode: false, enableAlbum: true });
      if (result.originalValue && this.pairBinding) { this.code = result.originalValue; }
    } catch { this.error = '扫码未完成，也可粘贴电脑上的配对码'; }
  }
  private async refresh(): Promise<void> {
    if (this.busy) { return; } const revision = this.revision; this.busy = true; this.error = '';
    try {
      const value = await this.cloud.run({ 'op': 'devices', 'name': 'HarmonyOS Codex Bridge' });
      if (revision !== this.revision) { return; }
      this.profiles = value['profiles'] as CloudProfile[] || []; this.devices = value['devices'] as CloudDevice[] || [];
      this.error = (value['errors'] as string[] || []).join('\n');
    } catch (error) { if (revision === this.revision) { this.error = (error as Error).message; } }
    finally { if (revision === this.revision) { this.busy = false; } }
  }
  private async command(value: ArchiveObject): Promise<ArchiveObject | null> {
    if (this.busy) { return null; } const revision = this.revision; this.busy = true; this.error = '';
    try { const result = await this.cloud.run(value); return revision === this.revision ? result : null; }
    catch (error) { if (revision === this.revision) { this.error = (error as Error).message; } return null; }
    finally { if (revision === this.revision) { this.busy = false; } }
  }
  private async signIn(): Promise<void> {
    if (this.replace) {
      const result = await this.getUIContext().getPromptAction().showDialog({ title: this.L('更新登录配置？'), message: this.L('验证成功后替换此配置；更换服务器或账号需重新配对。'),
        buttons: [{ text: this.L('取消'), color: this.c('muted') }, { text: this.L('继续'), color: this.c('text') }] }).catch(() => ({ index: 0 } as DialogResult));
      if (result.index !== 1) { return; }
    }
    const input: ArchiveObject = { 'op': 'login', 'serverType': this.custom ? 'custom' : 'official', 'login': this.login.trim(), 'password': this.password };
    this.password = '';
    if (this.custom) { input['origin'] = this.server.trim(); }
    if (this.replace) { input['replaceProfile'] = this.replace; }
    const result = await this.command(input);
    if (result) { this.onChanged(this.replace, 'login'); this.selectedProfile = ''; this.replace = ''; this.adding = false; await this.refresh(); }
  }
  private async remove(profile: CloudProfile, operation: string): Promise<void> {
    const confirmed = await this.getUIContext().getPromptAction().showDialog({ title: this.L(operation === 'logout' ? '退出云账号？' : '移除云配置？'),
      message: profile.label, buttons: [{ text: this.L('取消'), color: this.c('muted') }, { text: this.L('确认'), color: this.c('danger') }] }).then(value => value.index === 1);
    if (confirmed && await this.command({ 'op': operation, 'profile': profile.id })) { this.onChanged(profile.id, operation); this.selectedProfile = ''; await this.refresh(); }
  }
  private async pair(device: CloudDevice): Promise<void> {
    if (device.status === 'pending' && device.binding_id) { this.pairProfile = device.profile; this.pairBinding = device.binding_id; this.safety = device.safety || ''; return; }
    const command: ArchiveObject = { 'op': 'requestPairing', 'profile': device.profile, 'gateway': device.gateway.id, 'name': 'HarmonyOS Codex Bridge' };
    if (!['unpaired', 'pending'].includes(device.status)) {
      const confirmed = await this.getUIContext().getPromptAction().showDialog({ title: this.L('重新配对这台电脑？'), message: this.L('确认后重新核对电脑上的配对码。'),
        buttons: [{ text: this.L('取消'), color: this.c('muted') }, { text: this.L('继续'), color: this.c('text') }] }).then(value => value.index === 1);
      if (!confirmed) { return; } command['replacesBinding'] = device.binding_id;
    }
    const value = await this.command(command);
    if (value) { this.pairProfile = device.profile; this.pairBinding = value['binding'] as string; this.safety = value['safety'] as string; this.code = ''; }
  }
  private edit(profile: CloudProfile | null): void {
    this.replace = profile?.id || ''; this.login = profile?.login || ''; this.password = '';
    this.custom = profile?.serverType === 'custom'; this.server = profile?.customOrigin || '';
    this.animate(() => { this.adding = true; });
  }
  private async manageDevice(device: CloudDevice): Promise<void> {
    const paired = HomeDirectory.paired(device);
    const buttons: DialogButton[] = [{ text: this.L('取消'), color: this.c('muted') }, { text: this.L(paired ? '重新配对' : '扫码配对'), color: this.c('text') }];
    if (paired) { buttons.push({ text: this.L('移除这台电脑'), color: this.c('danger') }); }
    const result = await this.getUIContext().getPromptAction().showDialog({ title: device.name || device.gateway.name, buttons }).catch(() => ({ index: 0 } as DialogResult));
    if (result.index === 1) { await this.pair(device); }
    if (result.index === 2) {
      const yes = await this.getUIContext().getPromptAction().showDialog({ title: this.L('移除这台电脑？'),
        message: this.L('仅移除此手机上的配对和电脑条目，保留缓存与草稿。云账号和电脑端不受影响。'),
        buttons: [{ text: this.L('取消'), color: this.c('muted') }, { text: this.L('移除'), color: this.c('danger') }] }).catch(() => ({ index: 0 } as DialogResult));
      if (yes.index === 1 && await this.command({ 'op': 'forgetBinding', 'profile': device.profile, 'gateway': device.gateway.id, 'binding': device.binding_id })) {
        this.devices = this.devices.filter(row => row.profile !== device.profile || row.binding_id !== device.binding_id);
        this.onChanged(device.profile, 'forgetBinding', device.binding_id); await this.refresh();
      }
    }
  }
  private openDevice(device: CloudDevice): void {
    if (device.status === 'active' && device.access_allowed !== false) { this.onOpen(device); }
    else if (HomeDirectory.paired(device)) { this.manageDevice(device); }
    else if (device.gateway.online) { this.pair(device); }
    else { this.error = this.L('这台电脑当前离线，请上线后配对'); }
  }
  @Builder
  deviceCard(device: CloudDevice) {
    Column({ space: 12 }) {
      Column({ space: 8 }) {
        Text(device.name || device.gateway.name).fontSize(17).fontWeight(FontWeight.Medium).fontColor(this.c('text')).width('100%')
        Row({ space: 8 }) {
          Circle().width(8).height(8).fill(device.gateway.online ? (this.dark ? '#73CDA6' : '#23815B') : Color.Transparent)
            .stroke(device.gateway.online ? (this.dark ? '#73CDA6' : '#23815B') : this.c('muted')).strokeWidth(1.5)
          Text(this.L(device.gateway.online ? '在线' : '离线')).fontSize(13).fontColor(this.c('muted'))
          Text(this.L(device.status === 'disabled' || device.access_allowed === false ? '已停用' : HomeDirectory.paired(device) ? '已配对' : device.status === 'pending' ? '待扫码配对' : '未配对')).fontSize(13).fontColor(this.c('muted'))
        }.width('100%')
        Text(device.source).fontSize(13).fontColor(this.c('muted')).width('100%').maxLines(2).textOverflow({ overflow: TextOverflow.Ellipsis })
      }.width('100%').onClick(() => { this.openDevice(device); }).enabled(!this.busy)
      Row({ space: 8 }) {
        PhoneAction({ label: '重命名', available: !this.busy, action: () => { this.alias = device.name || device.gateway.name; this.animate(() => { this.renameDevice = device; }); } }).layoutWeight(1)
        PhoneAction({ label: '管理', available: !this.busy, action: () => { this.manageDevice(device); } }).layoutWeight(1)
      }.width('100%')
    }.padding(16).width('100%').backgroundColor(this.c('surface')).borderRadius(16).transition(TransitionEffect.OPACITY)
  }
  build() {
    Column() {
      PhoneHeader({ title: this.pairBinding ? '扫码配对' : this.renameDevice ? '重命名电脑' : this.adding ? (this.replace ? '编辑登录配置' : '添加云服务') : this.selectedProfile ? '管理云服务' : '云服务', close: this.back })
      Scroll() {
        Column({ space: 16 }) {
          if (this.pairBinding) {
            Text(this.L('核对安全码') + ' ' + this.safety).fontSize(18).fontColor(this.c('text')).width('100%')
            PhoneAction({ label: '扫描配对码', primary: true, available: !this.busy, action: () => { this.scanPair(); } })
            PhoneField({ label: '配对码', value: this.code, placeholder: this.L('粘贴电脑上的完整配对码'), available: !this.busy, change: value => { this.code = value; } })
            PhoneAction({ label: '确认配对', available: !this.busy && !!this.code, action: async () => {
              if (await this.command({ 'op': 'pair', 'profile': this.pairProfile, 'binding': this.pairBinding, 'code': this.code.trim() })) {
                this.onChanged(this.pairProfile, 'pair'); this.pairBinding = ''; this.code = ''; await this.refresh();
              }
            } })
          } else if (this.renameDevice) {
            PhoneField({ label: '电脑名称', value: this.alias, available: !this.busy, change: value => { this.alias = value; } })
            PhoneAction({ label: '保存', primary: true, available: !this.busy, action: async () => {
              const device = this.renameDevice;
              if (device && await this.command({ 'op': 'rename', 'profile': device.profile, 'gateway': device.gateway.id, 'name': this.alias })) {
                this.renameDevice = null; this.onChanged(device.profile, 'rename'); await this.refresh();
              }
            } })
          } else if (this.adding) {
            Row({ space: 8 }) {
              PhoneAction({ label: '官方云服务', primary: !this.custom, available: !this.busy, action: () => { this.animate(() => { this.custom = false; this.password = ''; }); } }).layoutWeight(1)
              PhoneAction({ label: '自建云服务', primary: this.custom, available: !this.busy, action: () => { this.animate(() => { this.custom = true; this.password = ''; }); } }).layoutWeight(1)
            }.width('100%')
            Column({ space: 1 }) {
              if (this.custom) { PhoneField({ label: '服务器地址', value: this.server, placeholder: 'https://…', available: !this.busy, change: value => { this.server = value; } }).transition(TransitionEffect.OPACITY) }
              PhoneField({ label: '账号', value: this.login, available: !this.busy, change: value => { this.login = value; } })
              PhoneField({ label: '密码', value: this.password, secret: true, available: !this.busy, change: value => { this.password = value; } })
            }.width('100%').borderRadius(12).clip(true)
            PhoneAction({ label: this.busy ? '正在登录…' : '登录', primary: true, available: !this.busy && !!this.login.trim() && !!this.password && (!this.custom || !!this.server.trim()), action: () => { this.signIn(); } })
          } else {
            if (!this.selectedProfile) {
              Column({ space: 1 }) {
                ForEach(this.profiles, (profile: CloudProfile) => {
                  PhoneRow({ label: profile.label, value: profile.signedOut ? '已退出' : '已登录', icon: 'cloud', action: () => { this.animate(() => { this.selectedProfile = profile.id; }); } })
                }, (profile: CloudProfile) => JSON.stringify(profile))
                PhoneRow({ label: '添加云服务', icon: 'plus', action: () => { this.edit(null); } })
              }.width('100%').borderRadius(12).clip(true)
              PhoneToggle({ label: '隐藏未配对设备', checked: this.hideUnpaired, change: value => {
                this.cloud.setHideUnpaired(value).then(() => { this.hideUnpaired = value; this.onChanged('', 'visibility'); }).catch(() => { this.error = '无法保存设置'; });
              } })
            } else {
              ForEach(this.profiles.filter(profile => profile.id === this.selectedProfile), (profile: CloudProfile) => {
                Column({ space: 1 }) {
                  PhoneRow({ label: profile.signedOut ? '重新登录' : '编辑登录配置', value: profile.label, action: () => { this.edit(profile); } })
                  if (!profile.signedOut) { PhoneRow({ label: '退出云账号', available: !this.busy, action: () => { this.remove(profile, 'logout'); } }) }
                }.width('100%').borderRadius(12).clip(true)
              })
            }
            Row() {
              Text(this.L('云电脑')).fontSize(19).fontWeight(FontWeight.Bold).fontColor(this.c('text')).layoutWeight(1)
              if (this.busy) { LoadingProgress().width(22).height(22).color(this.c('muted')) }
              PhoneIconButton({ icon: 'refresh', label: '刷新状态', available: !this.busy, action: () => { this.refresh(); } })
            }.width('100%')
            // The filter applies to Home only. Administration always shows the
            // unpaired devices so pairing remains reachable.
            ForEach(this.devices.filter(device => !this.selectedProfile || device.profile === this.selectedProfile), (device: CloudDevice) => {
              this.deviceCard(device)
            }, (device: CloudDevice) => JSON.stringify(device))
            if (!this.devices.some(device => !this.selectedProfile || device.profile === this.selectedProfile)) {
              Text(this.L('暂无云电脑')).fontSize(15).fontColor(this.c('muted')).padding(24).width('100%').textAlign(TextAlign.Center)
            }
            ForEach(this.profiles.filter(profile => profile.id === this.selectedProfile), (profile: CloudProfile) => {
              PhoneRow({ label: '删除云服务配置', danger: true, available: !this.busy, action: () => { this.remove(profile, 'remove'); } })
            })
          }
          if (this.error) { Text(this.L(this.error)).fontSize(14).fontColor(this.c('danger')).width('100%').transition(TransitionEffect.OPACITY) }
        }.padding(20).width('100%').constraintSize({ maxWidth: 680 })
      }.layoutWeight(1).width('100%').align(Alignment.Top).scrollBar(BarState.Auto)
    }.width('100%').height('100%').backgroundColor(this.c('page')).transition(TransitionEffect.OPACITY)
  }
}
