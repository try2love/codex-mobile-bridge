'use strict';

// Runs inside the packaged renderer. Only the readiness checks poll, never the save.
module.exports = async function saveAllowlist(ip) {
  const {dataDir} = await window.bridgeDesktop.snapshot();
  const root = document.getElementById('device-content');
  const dialog = document.getElementById('device-dialog');
  const action = (name) => root.querySelector('[data-act="' + name + '"]');
  async function ready() {
    const end = Date.now() + 5000;
    while (root.inert && Date.now() < end) await new Promise((resolve) => setTimeout(resolve, 50));
    if (root.inert) throw Error('Device management timed out');
  }
  document.querySelector('[data-tab="devices"]').click();
  await ready();
  for (const step of ['ip', 'allowlist', 'add']) action(step).click();
  dialog.querySelector('textarea').value = ip;
  dialog.querySelector('[type=submit]').click();
  const only = root.querySelector('#device-only');
  if (!only.checked) only.click();
  action('save').click();
  dialog.querySelector('[type=submit]').click();
  await ready();
  if (action('save') || dialog.open) throw Error('IP rules were not saved');
  return (await window.bridgeDesktop.devices({action: 'list'}, dataDir)).policy;
};
