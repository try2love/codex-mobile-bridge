import asyncio
import json
import unittest
import uuid
from types import SimpleNamespace

from bridge.features.network.cloud_session import Session, Stream


class CloudMultiplex(unittest.IsolatedAsyncioTestCase):
    async def test_completed_responses_awaiting_late_ack_do_not_reject_next_batch(self):
        received=[]
        owner=SimpleNamespace(large_streams=0)
        async def forward(stream,request,body):
            await stream.send({'kind':'response_start','status':200,'headers':{}})
            await stream.send({'kind':'response_end'})
            stream.response_complete=True
            await stream.receive(10)
        owner.forward_http=forward
        async def record(data):received.append(json.loads(data[1:]))
        channel=SimpleNamespace(owner=owner,binding='synthetic',channel='synthetic',mobile=b'key',
            queue=asyncio.Queue(128),record=record,
            cipher=SimpleNamespace(encrypt=lambda v:v,decrypt=lambda v:v))
        session=Session(channel)
        task=asyncio.create_task(session.run())
        async def until(predicate):
            while not predicate():
                await asyncio.sleep(.001)
        try:
            for batch in range(3):
                for identity in range(batch*8+1,batch*8+9):
                    request={'kind':'request','stream_id':identity,'id':str(uuid.uuid4()),'method':'GET',
                             'path':'/api/auth','content_type':'application/json','headers':{},'length':0}
                    for value in [request,{'kind':'request_end','stream_id':identity}]:
                        await channel.queue.put(b'\0'+json.dumps(value).encode())
                await asyncio.wait_for(until(lambda: sum(v['kind']=='response_end' for v in received)>=(batch+1)*8),3)
                self.assertLessEqual(len(session.streams),8)
            self.assertFalse(any(v['kind']=='stream_error' for v in received))
            # Retired confirmations are accepted as harmless late stream records.
            await channel.queue.put(b'\0'+json.dumps({'kind':'response_ack','stream_id':1}).encode())
            await channel.queue.put(b'\0'+json.dumps({'kind':'ping','stream_id':0,'id':'test'}).encode())
            await asyncio.wait_for(until(lambda: any(v['kind']=='pong' for v in received)),3)
        finally:
            task.cancel()
            await asyncio.gather(task,return_exceptions=True)

    async def test_interactive_frames_overtake_file_chunks_without_starving_or_reordering_a_stream(self):
        encrypted, sent = [], []
        done = asyncio.Event()

        def encrypt(data):
            encrypted.append(data)
            return data

        async def record(data):
            sent.append(data)
            if len(sent) == 13:
                done.set()

        channel = SimpleNamespace(owner=SimpleNamespace(large_streams=0), binding='fixture', mobile=None,
                                  cipher=SimpleNamespace(encrypt=encrypt), record=record)
        session = Session(channel)
        bulk, approval, status = [Stream(session, i) for i in (1, 2, 3)]
        await bulk.promote_large()
        for i in range(3):
            await bulk.send_body(bytes([i]))
        await bulk.send({'kind': 'response_end'})
        for i in range(8):
            await approval.send_body(bytes([i]))
        await status.send_body(b'state')
        self.assertEqual(encrypted, [])
        task = asyncio.create_task(session.writer.run())
        try:
            await asyncio.wait_for(done.wait(), 2)
            self.assertEqual(sent, encrypted)
            ids = [int.from_bytes(data[1:9], 'big') if data[0] else json.loads(data[1:])['stream_id']
                   for data in sent]
            self.assertEqual(ids[:2], [2, 3])
            self.assertEqual(ids[4], 1)
            for stream, count in ((bulk, 3), (approval, 8)):
                bodies = [frame[9:] for frame, key in zip(sent, ids) if key == stream.identity and frame[0]]
                self.assertEqual(bodies, [bytes([i]) for i in range(count)])
            self.assertEqual(json.loads([frame for frame, key in zip(sent, ids) if key == 1][-1][1:])['kind'],
                             'response_end')
        finally:
            task.cancel()
            await asyncio.gather(task, return_exceptions=True)
