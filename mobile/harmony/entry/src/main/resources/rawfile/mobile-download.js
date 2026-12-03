(() => {
  if (window !== window.top || window.BridgeNativeDownload) return;
  window.BridgeNativeDownload = true;
  const nativePrompt = window.prompt.bind(window);
  const command = 'codexbridge-save-file:__BRIDGE_CLIPBOARD_TOKEN__';
  const maxBytes = 18 * 1024 * 1024;
  const maxCachedBlobs = 16;
  const maxCachedTotalBytes = 32 * 1024 * 1024;
  const blobMap = new Map();
  let cachedTotalBytes = 0;
  let saving = false;

  const deleteCached = (url) => {
    const entry = blobMap.get(url);
    if (!entry) return;
    blobMap.delete(url);
    cachedTotalBytes = Math.max(0, cachedTotalBytes - entry.size);
  };

  const origCreateObjectURL = URL.createObjectURL.bind(URL);
  URL.createObjectURL = function (obj) {
    const url = origCreateObjectURL(obj);
    if (typeof Blob !== 'undefined' && obj instanceof Blob && obj.size <= maxBytes) {
      deleteCached(url);
      blobMap.set(url, obj);
      cachedTotalBytes += obj.size;
      while (blobMap.size > maxCachedBlobs || cachedTotalBytes > maxCachedTotalBytes) {
        const oldest = blobMap.keys().next().value;
        if (oldest === undefined) break;
        deleteCached(oldest);
      }
    }
    return url;
  };

  const origRevokeObjectURL = URL.revokeObjectURL.bind(URL);
  URL.revokeObjectURL = function (url) {
    deleteCached(url);
    return origRevokeObjectURL(url);
  };

  const toBase64 = (bytes) => {
    const chunkSize = 0x8000;
    const parts = [];
    for (let i = 0; i < bytes.length; i += chunkSize) {
      parts.push(String.fromCharCode.apply(null, bytes.subarray(i, i + chunkSize)));
    }
    return btoa(parts.join(''));
  };

  const sizeExceededError = () => {
    const error = new Error('文件超过 18 MB，请在系统浏览器中下载保存');
    error.code = 'BLOB_TOO_LARGE';
    return error;
  };

  const readBoundedStream = async (response) => {
    const lengthHeader = Number(response.headers?.get?.('content-length') || 0);
    if (Number.isFinite(lengthHeader) && lengthHeader > maxBytes) {
      await response.body?.cancel?.().catch?.(() => {});
      throw sizeExceededError();
    }
    if (response.body?.getReader) {
      const reader = response.body.getReader();
      const chunks = [];
      let total = 0;
      try {
        while (true) {
          const { done, value } = await reader.read();
          if (done) break;
          if (!value || !value.byteLength) continue;
          total += value.byteLength;
          if (total > maxBytes) {
            await reader.cancel().catch(() => {});
            throw sizeExceededError();
          }
          chunks.push(value);
        }
      } finally {
        reader.releaseLock?.();
      }
      const merged = new Uint8Array(total);
      let offset = 0;
      for (const chunk of chunks) {
        merged.set(chunk, offset);
        offset += chunk.byteLength;
      }
      return merged;
    }
    const bytes = new Uint8Array(await response.arrayBuffer());
    if (bytes.length > maxBytes) throw sizeExceededError();
    return bytes;
  };

  const readBlobBytes = async (href) => {
    const cached = blobMap.get(href);
    if (cached) {
      if (cached.size > maxBytes) throw sizeExceededError();
      const bytes = new Uint8Array(await cached.arrayBuffer());
      if (bytes.length > maxBytes) throw sizeExceededError();
      return bytes;
    }
    try {
      const response = await fetch(href);
      return await readBoundedStream(response);
    } catch (error) {
      if (error?.code === 'BLOB_TOO_LARGE') throw error;
      return await new Promise((resolve, reject) => {
        const xhr = new XMLHttpRequest();
        xhr.open('GET', href, true);
        xhr.responseType = 'arraybuffer';
        xhr.onprogress = (event) => {
          if ((event.lengthComputable && event.total > maxBytes) || event.loaded > maxBytes) {
            xhr.abort();
            reject(sizeExceededError());
          }
        };
        xhr.onload = () => {
          if (!xhr.response) { reject(new Error('empty xhr response')); return; }
          const bytes = new Uint8Array(xhr.response);
          if (bytes.length > maxBytes) { reject(sizeExceededError()); return; }
          resolve(bytes);
        };
        xhr.onerror = () => reject(new Error('xhr blob failed'));
        xhr.send();
      });
    }
  };

  const saveBlobUrl = async (href, filename) => {
    if (saving) return;
    saving = true;
    try {
      const bytes = await readBlobBytes(href);
      const payload = JSON.stringify({
        name: (filename || 'download').trim() || 'download',
        dataBase64: toBase64(bytes)
      });
      if (nativePrompt(command, payload) !== 'saving') {
        document.dispatchEvent(new CustomEvent('bridge-message-error', { detail: '调起系统保存失败，请重试' }));
      }
    } catch (error) {
      const detail = error?.code === 'BLOB_TOO_LARGE' ? error.message : '读取文件数据失败，请重试';
      document.dispatchEvent(new CustomEvent('bridge-message-error', { detail }));
    } finally {
      saving = false;
    }
  };

  const downloadIntent = (anchor) => {
    if (!anchor) return null;
    const href = anchor.getAttribute?.('href') || anchor.href || '';
    if (!href.startsWith('blob:')) return null;
    const hasDownload = anchor.hasAttribute?.('download') ?? (typeof anchor.download === 'string' && anchor.download.length > 0);
    if (!hasDownload) return null;
    const name = anchor.getAttribute?.('download') || anchor.download || anchor.textContent?.trim() || 'download';
    return { href, name };
  };

  const originalClick = HTMLAnchorElement.prototype.click;
  HTMLAnchorElement.prototype.click = function () {
    const intent = downloadIntent(this);
    if (intent) {
      saveBlobUrl(intent.href, intent.name);
      return;
    }
    return originalClick.apply(this, arguments);
  };

  document.addEventListener('click', (event) => {
    const anchor = event.target?.closest?.('a[href^="blob:"][download]');
    if (!anchor || event.defaultPrevented) return;
    const intent = downloadIntent(anchor);
    if (!intent) return;
    event.preventDefault();
    saveBlobUrl(intent.href, intent.name);
  });
})();
