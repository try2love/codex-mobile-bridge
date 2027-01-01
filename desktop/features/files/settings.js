'use strict';
{
  const api = window.bridgeDesktop;
  const available = api.capabilities?.fileTransfer ?? api.desktopServiceMode !== 'cli-only';
  const field = BridgeFileActions.mountSettings(document.querySelector('[data-panel=advanced]'),
    value => api.transferSettings(value), {ready: () => available});
  field.id = 'file-transfer-settings';
  field.disabled = !available;
}
