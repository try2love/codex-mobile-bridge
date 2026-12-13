import { backgroundTaskManager } from '@kit.BackgroundTasksKit';
import { notificationManager } from '@kit.NotificationKit';
import { TaskNotifications } from './TaskNotifications';

/** Give the current notification streams one shared, non-renewable delivery window. */
export class NotificationHandoff {
  private finish: (() => void) | undefined = undefined;

  end(): void { this.finish?.(); }

  pause(receivers: TaskNotifications[], enabled: boolean, closeCloud: () => void): void {
    if (this.finish) { return; }
    const pending = new Set<TaskNotifications>();
    let id = -1;
    const finish = (): void => {
      if (this.finish !== finish) { return; }
      this.finish = undefined;
      for (const receiver of pending) { receiver.visibility(false); }
      pending.clear();
      try { backgroundTaskManager.cancelSuspendDelay(id); } catch {}
      closeCloud();
    };
    try {
      if (enabled && notificationManager.isNotificationEnabledSync()) {
        for (const receiver of receivers) { if (receiver.canFinishDelivery()) { pending.add(receiver); } }
      }
      if (pending.size > 0) {
        id = backgroundTaskManager.requestSuspendDelay('完成当前任务通知同步', finish).requestId;
        this.finish = finish;
      }
    } catch { pending.clear(); }
    for (const receiver of receivers) {
      if (!pending.has(receiver)) { receiver.visibility(false); continue; }
      receiver.visibility(false, () => {
        pending.delete(receiver);
        if (!pending.size) { finish(); }
      });
    }
    if (!this.finish) { closeCloud(); }
  }
}
