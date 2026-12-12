(() => {
  // Android can inject again after same-document navigation.
  if (window !== window.top || window.BridgeNativeClipboard) return;
  window.BridgeNativeClipboard = true;
  const nativePrompt = window.prompt.bind(window);
  const command = 'codexbridge-copy:__BRIDGE_CLIPBOARD_TOKEN__';
  let nativeLanguage = '__BRIDGE_NATIVE_LANGUAGE__';
  const syncLanguage = () => {
    if (typeof BridgeI18n === 'undefined') return;
    const language = BridgeI18n.language();
    if (language === nativeLanguage) return;
    // Older gateways apply their own preference after /api/auth. Neither screen
    // can be edited during bootstrap, so don't save that value as a user choice.
    if (document.getElementById?.('app')?.hidden && document.getElementById('login')?.hidden) {
      Promise.resolve().then(() => window.BridgeNativeLanguage.apply(nativeLanguage));
      return;
    }
    if (nativePrompt('codexbridge-language:__BRIDGE_CLIPBOARD_TOKEN__', language) === 'saved') nativeLanguage = language;
  };
  window.BridgeNativeLanguage = {
    get value() { return nativeLanguage; },
    apply(language) {
      if (!['zh', 'en'].includes(language)) return;
      nativeLanguage = language;
      const field = document.getElementById?.('phone-language');
      if (typeof field?.onchange === 'function' && typeof BridgeI18n !== 'undefined' && BridgeI18n.language() !== language) {
        field.value = language; field.onchange();
      }
    }
  };
  document.addEventListener('bridge-language', syncLanguage);
  // An existing WebView can reload an injection script created before the user changed languages.
  const restoreLanguage = () => {
    if (!['en', 'zh'].includes(nativeLanguage)) return;
    const current = nativePrompt('codexbridge-language:__BRIDGE_CLIPBOARD_TOKEN__', '');
    window.BridgeNativeLanguage.apply(['zh', 'en'].includes(current) ? current : nativeLanguage);
  };
  if (document.readyState !== 'loading') restoreLanguage();
  let clicked = false;
  document.addEventListener('click', event => {
    clicked = event.isTrusted && !!event.target.closest?.('.message-copy, .code-copy');
  }, true);
  const install = () => {
    if (!window.BridgeClipboard) return;
    window.BridgeClipboard.copy = async (getText, button) => {
      if (button.disabled || !clicked) return;
      clicked = false;
      const translate = text => typeof BridgeI18n === 'undefined' ? text : BridgeI18n.t(text);
      const label = button.textContent;
      button.disabled = true;
      button.textContent = translate('正在读取…');
      try {
        const text = await getText();
        if (typeof text !== 'string') throw new Error('无法读取复制内容');
        if (text.length > 262144) throw new Error('内容过长，请分段复制');
        if (nativePrompt(command, text) !== 'copied') throw new Error('复制失败，请重试');
        button.textContent = translate('已复制');
        setTimeout(() => { button.textContent = label; }, 2500);
      } catch (error) {
        button.textContent = label;
        document.dispatchEvent(new CustomEvent('bridge-message-error', { detail: error.message }));
      } finally {
        button.disabled = false;
      }
    };
  };
  install();
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', () => { install(); restoreLanguage(); }, { once: true });
  }
})();
