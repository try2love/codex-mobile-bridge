// Synthetic data only. No chat IDs, gateway addresses, credentials, or real commands are executed.
export const tools = [
  { id: 'search', label: '搜索通知入口', command: 'rg "notify|notification" web/features/notifications', output: 'notification-settings.js:18  renderNotificationSettings\nnotification-preferences.js:7  loadNotificationPreferences', seconds: '1 秒' },
  { id: 'prefs', label: 'notification-preferences.js', command: 'sed -n \'1,120p\' web/features/notifications/notification-preferences.js', output: 'export const defaults = { enabled: true };\n\nexport function savePreferences(value) {\n  localStorage.setItem("notifications", JSON.stringify(value));\n}', seconds: '1 秒' },
  { id: 'settings', label: 'notification-settings.js', command: 'sed -n \'1,120p\' web/features/notifications/notification-settings.js', output: 'export function renderNotificationSettings(preferences) {\n  return notificationSection(preferences);\n}', seconds: '1 秒' },
  { id: 'notify', label: 'dispatch-notification.js', command: 'cat web/features/notifications/dispatch-notification.js', output: 'if (Notification.permission === "granted") {\n  new Notification(title, options);\n}', seconds: '1 秒' },
  { id: 'tests', label: 'notification-preferences.test.js', command: 'cat tests/notification-preferences.test.js', output: 'test("保存通知偏好", () => {\n  assert.deepEqual(loadPreferences(), { enabled: true });\n});', seconds: '1 秒' },
  { id: 'permission', label: '搜索系统权限请求', command: 'rg "requestPermission" web', output: 'notification-permission.js:22  Notification.requestPermission()\n没有其他调用入口。', seconds: '2 秒' },
];
export const verification = [
  { id: 'test-run', label: 'npm run test:notifications', command: 'npm run test:notifications', output: '✓ 默认静音\n✓ 保存声音开关\n✓ 重启后恢复偏好\n✓ 静音时继续显示通知\n✓ 已授予系统权限\n✓ 未授予系统权限\n✓ 重复完成事件去重\n✓ 保留现有通知偏好\n\n8 passed, 0 failed', seconds: '4 秒' },
];
// [kind, old line, new line, code]. Counts are derived from the visible mock patch.
export const files = [
  { id: 'preferences', name: 'notification-preferences.js', directory: 'web/features/notifications', hunks: [
    { label: '@@ −8,3 +8,6 @@ defaults', lines: [
      ['context',8,8,'export const defaults = {'], ['deletion',9,'','  enabled: true,'],
      ['addition','',9,'  enabled: true,'], ['addition','',10,'  sound: false,'],
      ['addition','',11,'  groupByTask: true,'], ['addition','',12,'  deduplicate: true,'], ['context',10,13,'};'],
    ] },
    { label: '@@ −24,2 +27,4 @@ dispatchNotification', lines: [
      ['context',24,27,'const options = { body };'], ['addition','',28,'options.silent = !preferences.sound;'],
      ['addition','',29,'options.tag = task.id;'], ['context',25,30,'return new Notification(title, options);'],
    ] },
  ] },
  { id: 'settings', name: 'notification-settings.js', directory: 'web/features/notifications', hunks: [
    { label: '@@ −36,4 +36,8 @@ renderNotificationSettings', lines: [
      ['context',36,36,'return section({'], ['deletion',37,'','  fields: [enabled],'],
      ['addition','',37,'  fields: [enabled, sound],'], ['addition','',38,'  sound: {'],
      ['addition','',39,'    label: "播放通知声音",'], ['addition','',40,'    checked: preferences.sound,'],
      ['addition','',41,'  },'], ['context',38,42,'  onChange: savePreferences,'], ['context',39,43,'});'],
    ] },
  ] },
  { id: 'tests', name: 'notification-preferences.test.js', directory: 'tests', hunks: [
    { label: '@@ −12,4 +12,9 @@ notifications', lines: [
      ['deletion',12,'','test("保存通知偏好", () => {'], ['deletion',13,'','  assert.equal(preferences.enabled, true);'],
      ['addition','',12,'test("声音默认关闭", () => {'], ['addition','',13,'  assert.equal(preferences.sound, false);'],
      ['context',14,14,'});'], ['context',15,15,''], ['addition','',16,'test("保存声音开关", () => {'],
      ['addition','',17,'  savePreferences({ sound: true });'], ['addition','',18,'  assert.equal(loadPreferences().sound, true);'],
      ['addition','',19,'  assert.equal(Notification.permission, "granted");'], ['addition','',20,'});'],
    ] },
  ] },
];
export const agents = {
  ui: { name: 'Mira', initial: 'M', color: 'violet', role: '界面检查', task: '检查声音开关与通知权限的分组，确保键盘和触摸操作都可用。', result: '声音开关独立于通知权限，默认关闭。窄屏没有多余说明，开关标签与点击区域保持一致。', logs: [['00:14','读取通知设置'], ['00:37','核对开关标签与默认值'], ['01:21','完成界面检查']] },
  test: { name: 'Orion', initial: 'O', color: 'amber', role: '通知测试', task: '验证默认静音、保存偏好与系统通知权限，确认原有通知仍能显示。', result: '8 项测试通过。静音不影响通知展示，系统权限没有被重复请求。', logs: [['00:15','读取通知测试'], ['01:05','补充静音与持久化用例'], ['02:48','运行 8 项测试'], ['03:06','全部通过']] },
};
export const phaseLabels = ['正在检查通知入口', '正在并行检查', '正在修改文件', '等待确认', '正在运行测试', '运行了 3 分 12 秒'];
