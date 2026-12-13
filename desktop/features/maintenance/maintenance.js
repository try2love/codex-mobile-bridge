'use strict';

function DesktopMaintenance({ $, api, t, feedback, read, startupSaved, chooseDirectory }) {
  let generation = 0,
    transferRevision = 0,
    logRevision = 0,
    writing = false;
  const login = $('login-startup'),
    app = $('auto-start');
  const limit = $('file-limit-dialog'),
    directory = $('data-dir-dialog');
  const form = $('file-limit-form');
  let transferSaving = false;
  const { block, input, caption } = DesktopUI.field('file-limit', '上限（MiB）', {
    type: 'number',
    required: true,
    min: 1,
    max: 1048576,
    step: 1,
  });
  form.append(block);
  const { save, cancel, error } = DesktopUI.formActions(form, '保存', '取消');
  for (const dialog of document.querySelectorAll('.maintenance-dialog')) {
    dialog.querySelector('.dialog-close').onclick = () => dialog.close();
  }

  function render() {
    const value = read();
    if (!value) return;
    const status = value.loginStartup;
    $('login-startup-setting').hidden = !status?.supported;
    $('login-startup-hint').textContent = status?.requiresApproval ? t('请在系统设置的登录项中允许此应用。') : '';
    if (!writing) {
      login.checked = !!(status?.supported && (status.enabled || status.requiresApproval));
      app.checked = login.checked || value.preferences.autoStart;
    }
    login.disabled = writing;
    app.disabled = writing || login.checked;
    $('directory-path').textContent = $('data-dir').textContent = value.dataDir;
  }

  async function startup(system) {
    if (writing || !read()) return;
    const revision = generation;
    if (login.checked) app.checked = true;
    writing = true;
    render();
    try {
      const changes = { autoStart: app.checked };
      if (system) changes.loginStartup = login.checked;
      const result = await api.startupSettings(changes, read().dataDir);
      if (generation === revision) startupSaved(result);
    } catch (e) {
      if (generation === revision) feedback(e.message, true);
    } finally {
      if (generation === revision) {
        writing = false;
        render();
      }
    }
  }
  login.onchange = () => startup(true);
  app.onchange = () => startup(false);

  $('row-data-dir').onclick = () => directory.showModal();
  $('open-data').onclick = () => {
    directory.close();
    return api.open('data').catch((e) => feedback(e.message, true));
  };
  $('choose-data').onclick = () => {
    directory.close();
    return chooseDirectory();
  };

  async function transfer(changes) {
    if (transferSaving || !read()) return;
    const revision = ++transferRevision;
    transferSaving = !!changes;
    input.disabled = save.disabled = true;
    error.textContent = '';
    try {
      const value = await api.transferSettings(changes, read().dataDir);
      if (revision !== transferRevision) return;
      input.value = value.clickDownloadMiB;
      $('file-limit-value').textContent = value.clickDownloadMiB + ' MiB';
      input.disabled = save.disabled = false;
      if (changes) {
        limit.close();
        feedback('已保存，立即生效');
      } else if (limit.open) input.focus();
    } catch (e) {
      if (revision !== transferRevision) return;
      if (changes) input.disabled = save.disabled = false;
      if (limit.open) error.textContent = t(e.message);
      else feedback(e.message, true);
    } finally {
      if (revision === transferRevision) transferSaving = false;
    }
  }
  $('row-file-limit').onclick = () => {
    caption.textContent = t('上限（MiB）');
    save.textContent = t('保存');
    cancel.textContent = t('取消');
    limit.showModal();
    return transfer();
  };
  cancel.onclick = () => limit.close();
  form.onsubmit = (event) => {
    event.preventDefault();
    if (!save.disabled) return transfer({ clickDownloadMiB: Number(input.value) });
  };

  async function logs() {
    const revision = ++logRevision;
    $('refresh-logs').disabled = true;
    try {
      const { text } = await api.logs(read().dataDir);
      if (revision !== logRevision) return;
      $('log-output').textContent = text || t('暂无运行日志');
      $('log-output').scrollTop = 0;
      $('copy-logs').disabled = !text;
    } catch (e) {
      if (revision === logRevision) feedback(e.message, true);
    } finally {
      if (revision === logRevision) $('refresh-logs').disabled = false;
    }
  }
  $('refresh-logs').onclick = logs;
  $('copy-logs').onclick = async () => {
    const revision = generation;
    try {
      await navigator.clipboard.writeText($('log-output').textContent);
      if (revision === generation) feedback('已复制');
    } catch (e) {
      if (revision === generation) feedback(e.message, true);
    }
  };

  function reset() {
    generation++;
    transferRevision++;
    transferSaving = false;
    logRevision++;
    writing = false;
    for (const dialog of document.querySelectorAll('.maintenance-dialog[open]')) dialog.close();
    input.value = $('file-limit-value').textContent = $('log-output').textContent = '';
    $('copy-logs').disabled = true;
    $('refresh-logs').disabled = false;
  }
  return { render, reset, logs, transfer };
}
