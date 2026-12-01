'use strict';
// Host identity and native layout readiness are separate from viewport size.
// These hints choose UI behavior only; native bridges still verify token/origin/frame.
const BridgeHost = (() => {
  function kind(userAgent = globalThis.navigator?.userAgent || '') {
    const match = /BridgeMobile\/[\w.-]+-(iOS|Android|HarmonyOS)(?:\s|$)/.exec(userAgent);
    return match ? ({iOS:'ios',Android:'android',HarmonyOS:'harmony'}[match[1]]) : 'browser';
  }
  function isNativeApp(userAgent) { return kind(userAgent) !== 'browser'; }
  function hasNativeLayout() {
    // Native injection can finish after deferred page scripts have executed.
    return !!globalThis.document?.documentElement?.classList.contains('bridge-mobile');
  }
  function isLegacySharedRelay() {
    return !!globalThis.window?.BridgeSharedRelay && !globalThis.window?.BridgeCloudWeb;
  }
  return Object.freeze({kind, isNativeApp, hasNativeLayout, isLegacySharedRelay});
})();
if (typeof module === 'object' && module.exports) module.exports = BridgeHost;
