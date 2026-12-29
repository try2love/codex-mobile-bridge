import { common } from '@kit.AbilityKit';
import { webview } from '@kit.ArkWeb';
import { picker } from '@kit.CoreFileKit';
import { DshMobileUrl } from '../services/DshMobile';
import { PhoneIconButton, PhoneStyle } from '../components/PhoneUi';

/** Separate ephemeral Web profile, without gateway scripts, JS proxies or cookies. */
@Component
export struct DshPage {
  target: string = '';
  onClose: () => void = () => {};
  onConnected: () => void = () => {};
  @StorageLink('phoneDark') dark: boolean = false;
  @StorageLink('phoneLanguage') language: string = 'zh';
  @State error: string = '';
  private controller: webview.WebviewController = new webview.WebviewController();
  private live: boolean = false;
  private failed: boolean = false;
  private touch: number = 0;
  aboutToAppear(): void { this.live = true; }
  aboutToDisappear(): void { this.live = false; }
  private allowed(): boolean { return this.live && DshMobileUrl.sameOrigin(this.controller.getUrl(), this.target); }
  build() {
    Column() {
      Row() {
        PhoneIconButton({ label: '电脑列表', action: this.onClose })
        Text('DSH Mobile').fontSize(18).fontColor(PhoneStyle.color('text', this.dark)).layoutWeight(1)
        PhoneIconButton({ icon: 'refresh', label: '刷新页面', action: () => { this.controller.refresh(); } })
      }.width('100%').padding({ left: 8, right: 8 }).backgroundColor(PhoneStyle.color('surface', this.dark))
      if (this.error) { Text(PhoneStyle.text(this.error, this.language)).fontColor(PhoneStyle.color('danger', this.dark)).padding(12) }
      Web({ src: this.target, controller: this.controller, incognitoMode: true })
        .width('100%').layoutWeight(1).javaScriptAccess(true).domStorageAccess(true).fileAccess(false).mixedMode(MixedMode.None)
        .multiWindowAccess(false).allowWindowOpenMethod(false)
        .onTouch(event => { if (event.type === TouchType.Down) { this.touch = Date.now(); } })
        .onLoadIntercept(event => {
          if (!event || !event.data.isMainFrame()) { return false; }
          return !DshMobileUrl.sameOrigin(event.data.getRequestUrl(), this.target);
        })
        .onOverrideUrlLoading(request => {
          const target = request.getRequestUrl();
          if (DshMobileUrl.sameOrigin(target, this.target)) { return false; }
          if (request.isRequestGesture()) {
            try {
              const safe = DshMobileUrl.connection(target);
              this.getUIContext().getPromptAction().showDialog({ title: PhoneStyle.text('在浏览器中打开？', this.language), message: DshMobileUrl.display(safe),
                buttons: [{ text: PhoneStyle.text('取消', this.language), color: '#777777' }, { text: PhoneStyle.text('打开', this.language), color: '#4961F5' }] }).then(result => {
                if (result.index === 1 && this.live) { (getContext(this) as common.UIAbilityContext).openLink(safe).catch(() => {}); }
              }).catch(() => {});
            } catch {}
          }
          return true;
        })
        .onPageBegin(() => { this.failed = false; this.error = ''; })
        .onPageEnd(() => { if (this.allowed() && !this.failed) { this.onConnected(); } })
        .onErrorReceive(event => { if (event?.request.isMainFrame()) { this.failed = true; this.error = 'DSH Mobile 暂不可用，请检查地址或刷新'; } })
        .onHttpErrorReceive(event => { if (event?.request.isMainFrame() && event.response.getResponseCode() >= 400) { this.failed = true; this.error = 'DSH Mobile 暂不可用，请检查地址或刷新'; } })
        .onSslErrorEventReceive(event => { this.failed = true; this.error = '无法验证服务器证书'; event?.handler.handleCancel(); })
        .onShowFileSelector(event => {
          if (!event) { return false; }
          if (!this.allowed() || Date.now() - this.touch > 1500) { event.result.handleFileList([]); return true; }
          this.touch = 0; const page = this.controller.getUrl();
          new picker.DocumentViewPicker(getContext(this) as common.UIAbilityContext).select({ maxSelectNumber: 10 }).then(files => {
            event.result.handleFileList(this.allowed() && page === this.controller.getUrl() ? files : []);
          }).catch(() => { event.result.handleFileList([]); }); return true;
        })
    }.width('100%').height('100%').backgroundColor(PhoneStyle.color('page', this.dark)).transition(TransitionEffect.OPACITY)
  }
}
