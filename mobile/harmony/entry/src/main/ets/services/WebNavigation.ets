/** Online and offline readers share the same dialog-first system Back policy. */
export class WebNavigation {
  static back(offline: boolean = false): string {
    const page = offline
      ? 'if(typeof window.OfflineChatReader?.back==="function")return window.OfflineChatReader.back();'
      : 'if(typeof window.BridgeNavigation?.back==="function")return window.BridgeNavigation.back();' +
        'if(window.BridgeWorkbench?.back())return true;' +
        'if(document.getElementById("app")?.classList.contains("chat-open")){document.getElementById("back")?.click();return true;}';
    return '(()=>{const dialog=document.querySelector("dialog[open]");if(dialog){' +
      'if(dialog.dispatchEvent(new Event("cancel",{cancelable:true})))dialog.close();return true;}' + page + 'return false;})()';
  }
}
