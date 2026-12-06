import { UIAbility, Want, AbilityConstant } from '@kit.AbilityKit';
import { NotificationRoute } from '../services/NotificationRoute';
import { window } from '@kit.ArkUI';

export default class EntryAbility extends UIAbility {
  onCreate(want: Want, _launchParam: AbilityConstant.LaunchParam): void { NotificationRoute.receive(want); }
  onNewWant(want: Want, _launchParam: AbilityConstant.LaunchParam): void {
    NotificationRoute.receive(want); this.context.eventHub.emit('bridge-notification');
  }
  onForeground(): void { this.context.eventHub.emit('bridge-foreground', true); }
  onBackground(): void { this.context.eventHub.emit('bridge-foreground', false); }
  onWindowStageCreate(windowStage: window.WindowStage): void {
    windowStage.loadContent('pages/Index');
  }
}
