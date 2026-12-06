"""Verified cloud API calls on the connector's existing HTTPS connection pool."""
import asyncio
import concurrent.futures
import json
import logging
import time

from bridge.features.network.cloud_account import CloudError


class CloudHTTP:
    """Synchronous account workers submit I/O to their owning connector loop."""
    def __init__(self, session):
        self.session = session
        self.loop = asyncio.get_running_loop()

    def __call__(self, request):
        future = asyncio.run_coroutine_threadsafe(self.request(request), self.loop)
        try:
            return future.result(timeout=25)
        except concurrent.futures.TimeoutError:
            future.cancel()
            raise CloudError('network_or_certificate_error') from None

    async def request(self, request):
        import aiohttp
        started = time.monotonic()
        stage = ('notice_reply' if '/reply/' in request.selector else
                 'notice_changed' if request.selector.endswith('/notifications/changed') else
                 'binding' if '/bindings' in request.selector else
                 'transport' if '/transport/' in request.selector else 'api')
        status = 0
        try:
            async with self.session.request(request.method, request.full_url, data=request.data,
                    headers=dict(request.header_items()), allow_redirects=False) as response:
                status = response.status
                if 300 <= status < 400:
                    raise CloudError('redirect_forbidden', status)
                raw = bytearray()
                async for chunk in response.content.iter_chunked(16384):
                    raw.extend(chunk)
                    if len(raw) > 65536:
                        raise CloudError('response_too_large')
                if status >= 400:
                    try:
                        code = json.loads(raw).get('code', 'unavailable')
                    except (ValueError, AttributeError):
                        code = 'unavailable'
                    if not isinstance(code, str) or not code.replace('_', '').isalnum() or len(code) > 80:
                        code = 'unavailable'
                    raise CloudError(code, status)
                return json.loads(raw)
        except (aiohttp.ClientError, asyncio.TimeoutError, OSError):
            raise CloudError('network_or_certificate_error') from None
        finally:
            logging.getLogger(__name__).info('cloud_http stage=%s status=%d elapsed_ms=%.1f',
                                             stage, status, (time.monotonic() - started) * 1000)
