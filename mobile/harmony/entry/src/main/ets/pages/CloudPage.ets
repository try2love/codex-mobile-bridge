import { scanBarcode, scanCore } from '@kit.ScanKit';
import { common } from '@kit.AbilityKit';
import { CloudAccount, CloudDevice, CloudProfile } from '../services/CloudAccount';
import { ArchiveObject } from '../services/OfflineArchive';

@Component
export struct CloudPage {
  cloud: CloudAccount = new CloudAccount();
  onOpen: (device: CloudDevice) => void = () => {};
  onChanged: (profile: string, operation: string) => void = () => {};
  onClose: () => void = () => {};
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
    this.adding = !this.profiles.length; this.refresh();
  }
  aboutToDisappear(): void { this.password = ''; this.code = ''; }
  private async scanPair(): Promise<void> {
    try {
      const result = await scanBarcode.startScanForResult(getContext(this) as common.UIAbilityContext, { scanTypes: [scanCore.ScanType.QR_CODE], enableMultiMode: false, enableAlbum: true });
      if (result.originalValue && this.pairBinding) { this.code = result.originalValue; }
    } catch { this.error = '扫码未完成，也可粘贴电脑上的配对码'; }
  }
  private async refresh(): Promise<void> {
    if (this.busy) { return; } this.busy = true; this.error = '';
    try {
      const value = await this.cloud.run({ 'op': 'devices', 'name': 'HarmonyOS Codex Bridge' });
      this.profiles = value['profiles'] as CloudProfile[] || []; this.devices = value['devices'] as CloudDevice[] || [];
      this.error = (value['errors'] as string[] || []).join('\n');
    } catch (error) { this.error = (error as Error).message; }
    finally { this.busy = false; }
  }
  private async command(value: ArchiveObject): Promise<ArchiveObject | null> {
    if (this.busy) { return null; } this.busy = true; this.error = '';
    try { return await this.cloud.run(value); }
    catch (error) { this.error = (error as Error).message; return null; }
    finally { this.busy = false; }
  }
  private async signIn(): Promise<void> {
    const input: ArchiveObject = { 'op': 'login', 'serverType': this.custom ? 'custom' : 'official', 'login': this.login.trim(), 'password': this.password };
    this.password = '';
    if (this.custom) { input['origin'] = this.server.trim(); }
    if (this.replace) { input['replaceProfile'] = this.replace; }
    const result = await this.command(input);
    if (result) { this.onChanged(this.replace, 'login'); this.replace = ''; this.adding = false; await this.refresh(); }
  }
  private async remove(profile: CloudProfile, operation: string): Promise<void> {
    const confirmed = await this.getUIContext().getPromptAction().showDialog({ title: operation === 'logout' ? '退出云账号？' : '移除云配置？',
      message: profile.label, buttons: [{ text: '取消', color: '#64748B' }, { text: '确认', color: '#B91C1C' }] }).then(value => value.index === 1);
    if (confirmed && await this.command({ 'op': operation, 'profile': profile.id })) { this.onChanged(profile.id, operation); await this.refresh(); }
  }
  private async pair(device: CloudDevice): Promise<void> {
    const command: ArchiveObject = { 'op': 'requestPairing', 'profile': device.profile, 'gateway': device.gateway.id, 'name': 'HarmonyOS Codex Bridge' };
    if (!['unpaired', 'pending'].includes(device.status)) {
      const confirmed = await this.getUIContext().getPromptAction().showDialog({ title: '重新配对这台电脑？', message: '确认后重新核对电脑上的配对码。',
        buttons: [{ text: '取消', color: '#64748B' }, { text: '继续', color: '#2563EB' }] }).then(value => value.index === 1);
      if (!confirmed) { return; } command['replacesBinding'] = device.binding_id;
    }
    const value = await this.command(command);
    if (value) { this.pairProfile = device.profile; this.pairBinding = value['binding'] as string; this.safety = value['safety'] as string; this.code = ''; }
  }
  build() {
    Column({ space: 12 }) {
      Row() { Text('云服务').fontSize(24).layoutWeight(1); Button('完成').onClick(() => { this.onClose(); }) }.width('100%')
      Scroll() {
        Column({ space: 12 }) {
          ForEach(this.profiles, (profile: CloudProfile) => {
            Column({ space: 6 }) {
              Text(profile.label).fontSize(16)
              Row({ space: 8 }) {
                Button('更新登录').enabled(!this.busy).onClick(() => { this.adding = true; this.replace = profile.id; this.login = profile.login; this.custom = profile.serverType === 'custom'; this.server = profile.customOrigin || ''; })
                Button('退出').enabled(!this.busy && !profile.signedOut).onClick(() => { this.remove(profile, 'logout'); })
                Button('移除').enabled(!this.busy).onClick(() => { this.remove(profile, 'remove'); })
              }
            }.padding(12).width('100%')
          }, (profile: CloudProfile) => profile.id)
          Button(this.adding ? '收起登录' : '添加云账号').onClick(() => { this.adding = !this.adding; this.password = ''; })
          if (this.adding) {
          Text(this.replace ? '更新云账号登录' : '添加云账号').fontSize(18)
          Row() { Text('自建云服务'); Toggle({ type: ToggleType.Switch, isOn: this.custom }).onChange(value => { this.custom = value; }); }
          if (this.custom) { TextInput({ text: this.server, placeholder: 'https://云服务地址' }).onChange(value => { this.server = value; }) }
          TextInput({ text: this.login, placeholder: '云账号' }).onChange(value => { this.login = value; })
          TextInput({ text: this.password, placeholder: '密码' }).type(InputType.Password).onChange(value => { this.password = value; })
          Button('登录').enabled(!this.busy && !!this.login && !!this.password && (!this.custom || !!this.server)).onClick(() => { this.signIn(); })
          }
          Row() {
            Text('隐藏未配对电脑').layoutWeight(1)
            Toggle({ type: ToggleType.Switch, isOn: this.hideUnpaired }).onChange(value => { this.hideUnpaired = value; })
            Button('刷新').enabled(!this.busy).onClick(() => { this.refresh(); })
          }.width('100%')
          ForEach(this.devices.filter(device => !this.hideUnpaired || device.status === 'active' || device.status === 'pending'), (device: CloudDevice) => {
            Column({ space: 6 }) {
              Text(device.name || device.gateway.name).fontSize(18)
              Text(device.source + (device.gateway.online ? ' · 在线' : ' · 离线')).fontSize(13)
              Row({ space: 8 }) {
                if (device.status === 'active') { Button('打开').enabled(!this.busy).onClick(() => { this.onOpen(device); }) }
                Button('重命名').enabled(!this.busy).onClick(() => { this.renameDevice = device; this.alias = device.name || device.gateway.name; })
                Button(device.status === 'active' ? '重新配对' : '配对').enabled(!this.busy && device.gateway.online).onClick(() => { this.pair(device); })
              }
            }.padding(12).width('100%')
          }, (device: CloudDevice) => device.profile + ':' + device.gateway.id)
          if (this.renameDevice) {
            TextInput({ text: this.alias, placeholder: '电脑名称' }).maxLength(80).onChange(value => { this.alias = value; })
            Button('保存名称').enabled(!this.busy).onClick(async () => {
              const device = this.renameDevice;
              if (device && await this.command({ 'op': 'rename', 'profile': device.profile, 'gateway': device.gateway.id, 'name': this.alias })) {
                this.renameDevice = null; this.onChanged(device.profile, 'rename'); await this.refresh();
              }
            })
            Button('取消重命名').onClick(() => { this.renameDevice = null; })
          }
          if (this.pairBinding) {
            Text('核对电脑上的安全码：' + this.safety)
            Button('扫描配对码').enabled(!this.busy).onClick(() => { this.scanPair(); })
            TextInput({ text: this.code, placeholder: '粘贴电脑上的完整配对码' }).onChange(value => { this.code = value; })
            Button('确认配对').enabled(!this.busy && !!this.code).onClick(async () => {
              if (await this.command({ 'op': 'pair', 'profile': this.pairProfile, 'binding': this.pairBinding, 'code': this.code.trim() })) {
                this.onChanged(this.pairProfile, 'pair'); this.pairBinding = ''; this.code = ''; await this.refresh();
              }
            })
          }
          if (this.busy) { Text('正在读取…') }
          if (this.error) { Text(this.error).fontColor($r('sys.color.ohos_id_color_warning')) }
        }.width('100%')
      }.layoutWeight(1)
    }.padding(20).width('100%').height('100%').backgroundColor($r('sys.color.ohos_id_color_background'))
  }
}
