import { UIAbility, Want, AbilityConstant } from '@kit.AbilityKit';
import { NotificationRoute } from '../services/NotificationRoute';
import { window } from '@kit.ArkUI';
import { pushService } from '@kit.PushKit';

export default class EntryAbility extends UIAbility {
  onCreate(want: Want, _launchParam: AbilityConstant.LaunchParam): void {
    // Must be registered synchronously; older/unsigned installs still use inbox catch-up.
    try { pushService.receiveMessage('DEFAULT', this, () => { this.context.eventHub.emit('bridge-push'); }); } catch {}
    NotificationRoute.receive(want);
  }
  onNewWant(want: Want, _launchParam: AbilityConstant.LaunchParam): void {
    NotificationRoute.receive(want); this.context.eventHub.emit('bridge-notification');
  }
  onForeground(): void { this.context.eventHub.emit('bridge-foreground', true); }
  onBackground(): void { this.context.eventHub.emit('bridge-foreground', false); }
  onWindowStageCreate(windowStage: window.WindowStage): void {
    windowStage.loadContent('pages/Index');
  }
}
