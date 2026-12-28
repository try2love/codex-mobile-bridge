"""A disposable CDP pipe peer. It consumes no model, credentials or network."""

import json
import os
import threading
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from unittest.mock import patch
from bridge.clients.zcode.pipe_rpc import PipeTransport, QuitUnsupported


@contextmanager
def peer(handler):
    r, w = os.pipe()
    rr, ww = os.pipe()
    transport = PipeTransport(w, rr, "/fixture/ZCode.app")
    calls = []
    errors = []

    def run():
        try:
            with os.fdopen(r, "rb", buffering=0) as source, os.fdopen(ww, "wb", buffering=0) as dest:
                buf = b""
                while True:
                    raw = source.read(65536)
                    if not raw:
                        break
                    buf += raw
                    while b"\0" in buf:
                        req, buf = buf.split(b"\0", 1)
                        msg = json.loads(req)
                        calls.append(msg)
                        for response in handler(transport, msg):
                            dest.write(json.dumps(response).encode() + b"\0")
        except BaseException as error:
            errors.append(error)

    thread = threading.Thread(target=run)
    thread.start()
    try:
        yield transport, calls
    finally:
        os.close(w)
        thread.join(1)
        os.close(rr)
        assert not thread.is_alive() and not errors, errors


def normal(transport, msg):
    result = {}
    method = msg["method"]
    s = msg.get("sessionId")
    if method == "Target.getTargets":
        result = {
            "targetInfos": [
                {"type": "page", "targetId": "wrong", "url": "https://example.invalid/"},
                {"type": "page", "targetId": "exact", "url": transport.window_url + "?x=1"},
            ]
        }
    elif method == "Target.attachToTarget":
        assert msg["params"] == {"targetId": "exact", "flatten": True}
        result = {"sessionId": "target-session"}
    elif method == "Runtime.evaluate":
        assert s == "target-session" and "location.href" in msg["params"]["expression"]
        result = {"result": {"value": {"ready": True}}}
        yield {"id": msg["id"], "sessionId": "unrelated", "result": {"result": {"value": False}}}
    elif method == "Target.detachFromTarget":
        assert msg["params"] == {"sessionId": "target-session"} and s is None
    else:
        raise AssertionError(method)
    yield {"id": msg["id"], **({"sessionId": s} if s else {}), "result": result}


@unittest.skipUnless(os.name == "posix", "POSIX byte pipe fixture")
class PipeTests(unittest.TestCase):
    def test_desktop_signin_is_a_guarded_argument_and_exceptions_are_redacted(self):
        with peer(normal) as (transport, _), patch.object(transport, '_rpc') as rpc:
            target = {'type':'page','url':transport.window_url,'targetId':'x'}
            def invoke(method, params, *args):
                if method == 'Target.getTargets':
                    return {'targetInfos':[target]}
                if method == 'Target.attachToTarget':
                    return {'sessionId':'session'}
                if method == 'Runtime.evaluate':
                    self.assertNotIn('fixture-data', params['expression'])
                    return {'result':{'objectId':'original'}}
                if method == 'Runtime.callFunctionOn':
                    self.assertNotIn('fixture-data', params['functionDeclaration'])
                    self.assertIn(transport.window_url, params['functionDeclaration'])
                    self.assertEqual(params['arguments'][0]['value']['body']['desktop'], 'fixture-data')
                    if fail:
                        raise ValueError('fixture-data')
                    return {'result':{'value':{**receipt,'secret':'fixture-data'}}}
                return {}
            rpc.side_effect = invoke
            request = {'action':'login-commit','body':{'desktop':'fixture-data'}}
            fail = False
            receipt = {'state': 'prepared', 'hasRuntime': False}
            self.assertEqual(transport.call({**request, 'action': 'login-prepare'}), receipt)
            receipt = {'state': 'applied'}
            self.assertEqual(transport.call(request), {'state':'applied'})
            receipt = {'state': 'verified', 'canCreate': True}
            self.assertEqual(transport.call({**request, 'action': 'login-verify'}), receipt)
            fail = True
            with self.assertRaisesRegex(ValueError, '未能核验') as caught:
                transport.call(request)
            self.assertNotIn('fixture-data', str(caught.exception))
            self.assertEqual(sum(c.args[0]=='Page.reload' for c in rpc.call_args_list),1)

    def test_cold_application_probe_waits_for_a_missing_window_but_rejects_ambiguous_targets(self):
        with peer(normal) as (transport, _), patch.object(transport, '_rpc') as rpc:
            rpc.return_value = {'targetInfos': []}
            self.assertEqual(transport.call({'action':'application'}), {'ready': False, 'stage': 'window'})
            target = {'type':'page','url':transport.window_url,'targetId':'x'}
            rpc.return_value = {'targetInfos': [target, {**target, 'targetId':'other'}]}
            with self.assertRaisesRegex(ValueError, '唯一定位'):
                transport.call({'action':'application'})
            rpc.side_effect = TimeoutError('slow')
            self.assertEqual(transport.call({'action':'application'}), {'ready': False, 'stage': 'waiting'})
            with self.assertRaises(TimeoutError):
                transport.call({'action':'list'})

    def test_original_pipe_accepts_native_prediction_without_reclassifying_it_as_a_send(self):
        from bridge.clients.zcode.pipe_rpc import ACTIONS
        self.assertIn('prediction', ACTIONS)
        with peer(normal) as (transport, _), patch.object(transport, '_with_window', return_value={'text':'continue'}) as send:
            self.assertEqual(transport.call({'action':'prediction','body':{'revision':1}}), {'text':'continue'})
            send.assert_called_once()
            self.assertEqual(send.call_args.args[0]['action'], 'prediction')
            with self.assertRaises(ValueError):
                transport.call({'action': 'unrecognized'})

    def test_long_history_streams_through_native_and_private_pipes_only(self):
        from bridge.clients.zcode.pipe_rpc import read_packet, write_packet
        from bridge.features.sessions.stream_json import StoredString
        body = '长消息' * 130000 + '最后一行'
        def history(transport, msg):
            for reply in normal(transport, msg):
                if msg['method'] == 'Runtime.evaluate' and reply.get('sessionId') == 'target-session':
                    reply['result']['result']['value'] = {'text': body}
                yield reply
        with peer(history) as (transport, _):
            document = transport.call({'action': 'history'})
            self.assertIsInstance(document['text'], StoredString)
            frames = []
            write_packet(document, frames.append, history=True)
            self.assertGreater(len(frames), 3)
            self.assertLess(max(map(len, frames)), 1024 * 1024)
            with self.assertRaises(ValueError):
                read_packet(iter(frames).__next__)
            result = read_packet(iter(frames).__next__, history=True)
            self.assertEqual(result['text'].slice(0, len(body)), body)
            self.assertFalse(transport.broken)

    def test_parallel_calls_serialize_and_filter_foreign_sessions(self):
        with peer(normal) as (t, seen), ThreadPoolExecutor(max_workers=4) as pool:
            self.assertEqual(list(pool.map(lambda _: t.probe(), range(4))), [{"ready": True, "pipeRevision": 1}] * 4)
            self.assertEqual(
                [m["method"] for m in seen],
                [
                    "Target.getTargets",
                    "Target.attachToTarget",
                    "Runtime.evaluate",
                    "Target.detachFromTarget",
                ]
                * 4,
            )
            self.assertEqual(len({m["id"] for m in seen}), len(seen))

    def test_only_explicit_attach_allows_a_slow_first_native_snapshot(self):
        with peer(normal) as (t, _):
            def budget(request, deadline):
                return deadline - time.monotonic(), request['expiresAt'] / 1000 - time.time()
            with patch.object(t, '_with_window', side_effect=budget):
                for action, expected in [('attach', 25), ('send', 12), ('detail', 12)]:
                    for limit in t.call({'action': action}):
                        self.assertLessEqual(limit, expected + .01)
                        self.assertGreater(limit, expected - 1)
                for limit in t.call({'action': 'attach', 'expiresAt': int(time.time()*1000) + 2000}):
                    self.assertLessEqual(limit, 2)
                    self.assertGreater(limit, 1)

    def test_explicit_quit_is_separate_from_normal_actions(self):
        def unsupported(_, message):
            yield {"id": message["id"], "error": {"code": -32601, "message": "Method not found"}}
        with peer(unsupported) as (t, calls):
            with self.assertRaises(ValueError):
                t.call({"action": "Browser.close"})
            with self.assertRaises(QuitUnsupported):
                t.request_quit()
            self.assertEqual([msg["method"] for msg in calls], ["Browser.close"])

    def test_wrong_and_duplicate_targets_never_attach(self):
        for count in (0, 2):

            def target(t, m):
                yield {
                    "id": m["id"],
                    "result": {
                        "targetInfos": [{"type": "page", "url": t.window_url, "targetId": "m"}] * count
                    },
                }

            with peer(target) as (t, seen):
                with self.assertRaises(ValueError):
                    t.probe()
                self.assertEqual(len(seen), 1)

    def test_timed_out_write_is_not_replayed_and_late_response_is_filtered(self):
        delayed = []

        def delay(t, m):
            if m["method"] == "Runtime.evaluate" and not delayed:
                delayed.extend(normal(t, m))
                return
            if m["method"] == "Target.detachFromTarget" and delayed:
                yield from delayed[:]
            yield from normal(t, m)

        with peer(delay) as (t, seen):
            with self.assertRaises(TimeoutError):
                t.call({"action": "send", "expiresAt": int(time.time() * 1000) + 120})
            self.assertEqual(t.probe(), {"ready": True, "pipeRevision": 1})
            self.assertEqual(sum(m["method"] == "Runtime.evaluate" for m in seen), 2)

    def test_no_generic_runtime_requests(self):
        with peer(normal) as (t, seen):
            with self.assertRaises(ValueError):
                t.call({"action": "Runtime.evaluate", "expression": "ignored"})
            self.assertFalse(seen)


if __name__ == "__main__":
    unittest.main()
