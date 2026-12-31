import base64
import copy
import http.client
import json
import os
import time
import unittest
import uuid
from pathlib import Path
import hashlib
from unittest.mock import patch

import test_bridge as support
from bridge.features.workspace.uploads import Uploads, MAX_FILE
from bridge.clients.codex.ipc import IPCError
from bridge.clients.codex.remote import upload_file

THREAD = support.THREAD
PNG = base64.b64decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jR7kAAAAASUVORK5CYII=')


class UploadActivityTests(unittest.TestCase):
    setUp = support.IntegrationTests.setUp
    tearDown = support.IntegrationTests.tearDown

    def test_tool_images_are_thread_scoped_and_read_without_owner_activation(self):
        session = self.bridge.session(THREAD)
        with session.condition:
            session.state = {'turns': [{'turnId': 'tool-turn', 'items': [
                {'type': 'mcpToolCall', 'id': 'shot', 'result': {'content': [
                    {'type': 'image', 'mimeType': 'image/png', 'data': base64.b64encode(PNG).decode()}]}}]}]}
            session.changed()
        identifier = hashlib.sha256(PNG).hexdigest()
        with patch.object(self.bridge, 'session', return_value=session) as lookup:
            result, variant = self.bridge.desktop_image_preview(THREAD, identifier)
            lookup.assert_called_once_with(THREAD, attach=False)
        self.assertEqual(result['previewBytes'], PNG)
        self.assertEqual(result['previewMime'], 'image/png')
        self.assertEqual(variant, 'tool')
        with self.assertRaises(KeyError):
            self.bridge.desktop_image_preview(THREAD, '0' * 64)
        with session.condition:
            session.state = {'turns': []}
            session.changed()
        with self.assertRaises(KeyError):
            self.bridge.desktop_image_preview(THREAD, identifier)
        self.assertEqual(self.calls(), [])

    def upload(self, name='报告.txt', data=b'fixture attachment'):
        return self.bridge.upload(THREAD, str(uuid.uuid4()), name, data)

    def calls(self, method='thread-follower-start-turn'):
        return [r for r in self.fixture.requests if r['method'] == method]

    def test_project_references_use_native_context_without_upload_and_bind_retries(self):
        project = self.root / 'project'; project.mkdir()
        file = project / '中文 file.txt'; file.write_text('fixture')
        directory = project / 'folder'; directory.mkdir()
        refs = [{'path': p.name, 'absolutePath': str(p)} for p in [file, directory]]
        original = self.bridge.store.get
        with patch.object(self.bridge.store, 'get', side_effect=lambda tid: {**original(tid), 'cwd': str(project)}):
            identifier = str(uuid.uuid4())
            result = self.bridge.send(THREAD, 'read references', identifier, references=refs)
            self.assertEqual(result['status'], 'accepted')
            self.bridge.send(THREAD, 'read references', identifier, references=refs)
            self.assertEqual(len(self.calls()), 1)
            context = self.calls()[0]['params']['turnStart']['context']
            self.assertEqual(context['fileAttachments'], [{'path': str(p), 'label': p.name} for p in [file, directory]])
            self.assertEqual(context['attachments'], [{'path': str(p), 'fsPath': str(p), 'label': p.name} for p in [file, directory]])
            self.assertEqual(context['localTurnMetadata'], {'fileAttachmentCount': 2})
            prompt = self.calls()[0]['params']['turnStart']['request']['input'][0]['text']
            self.assertIn(str(file), prompt)
            self.assertNotIn('[中文 file.txt]', prompt)
            with self.assertRaises(ValueError):
                self.bridge.send(THREAD, 'read references', identifier, references=refs[:1])
            self.assertFalse(self.bridge.uploads.root.exists())

    def test_multiple_files_and_image_only_use_original_owner_and_native_image_input(self):
        file, image = self.upload(), self.upload('photo.png', PNG)
        identifier = str(uuid.uuid4())
        self.assertEqual(self.fixture.requests, [])
        result = self.bridge.send(THREAD, '', identifier, attachments=[file['id'], image['id']])
        self.assertEqual(result['status'], 'accepted')
        call = self.calls()[0]
        self.assertEqual(call['targetClientId'], 'owner')
        turn = call['params']['turnStart']
        self.assertEqual(turn['request']['input'][1]['type'], 'localImage')
        self.assertEqual(Path(turn['request']['input'][1]['path']).read_bytes(), PNG)
        self.assertIn('# Files mentioned by the user:', turn['request']['input'][0]['text'])
        self.assertIn('## 报告.txt: ', turn['request']['input'][0]['text'])
        self.assertIn('## My request:', turn['request']['input'][0]['text'])
        self.assertEqual(turn['context']['fileAttachments'], [
            {'path': self.bridge.uploads.get(THREAD, file['id'])['path'], 'label': '报告.txt'},
            {'path': self.bridge.uploads.get(THREAD, image['id'])['path'], 'label': 'photo.png'},
        ])
        self.assertTrue(turn['context']['inheritThreadSettings'])
        self.assertEqual(turn['context']['attachments'][1]['isImageAttachment'], True)
        self.assertEqual(turn['context']['localTurnMetadata']['fileAttachmentCount'], 1)
        self.bridge.send(THREAD, '', identifier, attachments=[file['id'], image['id']])
        self.assertEqual(len(self.calls()), 1)
        with self.assertRaises(ValueError): self.bridge.send(THREAD, '', identifier, attachments=[file['id']])

    def test_queue_steer_and_goal_keep_attachments_and_objective(self):
        file = self.upload()
        self.fixture.state['threadRuntimeStatus']['type'] = 'active'
        session = self.bridge.session(THREAD)
        identifier = str(uuid.uuid4())
        self.bridge.send(THREAD, 'later', identifier, 'queue', attachments=[file['id']])
        self.assertEqual(self.bridge.view(THREAD)['submissions'][0]['attachments'], ['报告.txt'])
        self.bridge.send(THREAD, 'steer', str(uuid.uuid4()), 'steer', attachments=[file['id']])
        steer_text=self.calls('thread-follower-steer-turn')[0]['params']['input'][0]['text']
        self.assertTrue(steer_text.endswith('steer'))
        self.assertIn('## 报告.txt: ', steer_text)
        self.assertIn('报告.txt', json.dumps(self.calls('thread-follower-steer-turn')[0]['params']['restoreMessage']['context'], ensure_ascii=False))
        self.assertEqual(self.calls('thread-follower-steer-turn')[0]['params']['attachments'][0]['label'], '报告.txt')
        session.state['threadRuntimeStatus']['type'] = 'idle'
        key = THREAD+':'+identifier
        self.bridge._send_queued(session, key, self.bridge.submissions[key])
        self.assertEqual(self.calls()[0]['params']['turnStart']['context']['fileAttachments'][0]['label'], '报告.txt')
        with self.assertRaises(ValueError):
            self.bridge.send(THREAD, 'Exact objective', str(uuid.uuid4()), work_mode='goal', attachments=[file['id']])
        self.assertEqual(len(self.calls('thread-follower-start-turn')), 1)

    def test_upload_retry_and_host_chat_isolation(self):
        identifier = str(uuid.uuid4())
        first = self.bridge.upload(THREAD, identifier, 'file.txt', b'payload')
        self.assertEqual(first, self.bridge.upload(THREAD, identifier, 'file.txt', b'payload'))
        with self.assertRaises(ValueError): self.bridge.upload(THREAD, identifier, 'file.txt', b'changed')
        for store, thread in [(self.bridge.uploads, str(uuid.uuid4())), (Uploads(self.root/'another-host'), THREAD)]:
            with self.assertRaises(ValueError): store.resolve(thread, [identifier])
        for name in ('../private', 'x/y', 'x\\y', 'line\nbreak'):
            with self.assertRaises(ValueError): self.bridge.upload(THREAD, str(uuid.uuid4()), name, b'bad')
        with self.assertRaises(ValueError): self.upload(data=b'x'*(MAX_FILE+1))
        with self.assertRaises(ValueError): self.bridge.uploads.resolve(THREAD, [identifier]*2)

    def test_unknown_delivery_retains_same_file_and_does_not_resubmit(self):
        file = self.upload();identifier = str(uuid.uuid4())
        with patch.object(self.bridge, '_call', side_effect=IPCError('uncertain')) as call:
            with self.assertRaises(IPCError): self.bridge.send(THREAD, 'use file', identifier, attachments=[file['id']])
            self.assertEqual(self.bridge.send(THREAD, 'use file', identifier, attachments=[file['id']])['status'], 'unknown')
            self.assertEqual(call.call_count, 1)

    def test_remote_upload_is_idempotent_and_paths_are_not_local(self):
        received=[]
        def remote(*args):
            received.append(args);return '/remote/codex/uploads/file.png'
        self.bridge.uploads = Uploads(self.root/'remote-data', remote)
        self.bridge.host = self.fixture.host = 'remote:test'
        file = self.upload('image.png', PNG)
        self.bridge.send(THREAD, 'Read image', str(uuid.uuid4()), attachments=[file['id']])
        call = self.calls()[0]
        self.assertEqual(call['hostId'], 'remote:test')
        self.assertEqual(call['params']['turnStart']['request']['input'][1]['path'], '/remote/codex/uploads/file.png')
        with patch('bridge.clients.codex.remote.ssh_read', return_value={'path':'/remote/path'}) as ssh:
            self.assertEqual(upload_file('test-host', *received[0]), '/remote/path')
            self.assertEqual(ssh.call_args.args[0], 'test-host')
            compile(ssh.call_args.args[1], '<remote-upload>', 'exec')

    def test_remote_upload_digest_verification_runs_under_python_optimize(self):
        import contextlib, hashlib, io, json, tempfile
        captured = []
        def capture(alias, source, timeout=90):
            captured.append(source)
            return {'path': '/remote/path'}
        upload_file('test-host', 'thread-1', 'up-1', 'file.txt', b'hello', hashlib.sha256(b'hello').hexdigest(), reader=capture)
        upload_file('test-host', 'thread-1', 'up-1', 'file.txt', b'hello', '0' * 64, reader=capture)
        script, wrong_digest_script = captured
        # 验证即使在 optimize=1（对应 PYTHONOPTIMIZE=1 / python -O）下，哈希校验也不会被剥离
        code = compile(script, '<remote-upload-opt>', 'exec', optimize=1)
        with tempfile.TemporaryDirectory(dir=self.root) as home:
            with patch.dict('os.environ', {'CODEX_HOME': home}):
                with self.assertRaises(ValueError):
                    exec(compile(wrong_digest_script, '<bad-digest>', 'exec', optimize=1), {})
                buf = io.StringIO()
                with contextlib.redirect_stdout(buf):
                    exec(code, {})
                uploaded = Path(json.loads(buf.getvalue())['path'])
                self.assertEqual(uploaded.read_bytes(), b'hello')
                uploaded.write_bytes(b'tampered')
                with self.assertRaises(ValueError):
                    exec(code, {})

    def test_activity_follows_visible_chats_without_history_reads_or_activation(self):
        self.bridge.list()
        with patch.object(self.bridge.store, 'history', side_effect=AssertionError('No history for list')), patch('bridge.app.service.open_in_desktop', side_effect=AssertionError('No navigation')):
            rows = self.bridge.activity([THREAD, str(uuid.uuid4())])
            self.assertEqual(len(rows), 1)
            session = self.bridge.live[THREAD]
            with session.condition:
                self.assertTrue(session.condition.wait_for(lambda: session.connected, timeout=3))
            self.fixture.state['threadRuntimeStatus']['type'] = 'active'
            self.fixture.state['turns'] = [{'turnId': 'run', 'status': 'inProgress', 'items': []}]
            self.fixture.revision += 1;self.fixture.snapshot()
            with session.condition: self.assertTrue(session.condition.wait_for(lambda: session.state['threadRuntimeStatus']['type']=='active', timeout=2))
            self.assertEqual(self.bridge.activity([THREAD])[0]['status'], 'active')
            self.bridge._disconnected()
            with patch.object(self.bridge, '_attach'):
                self.assertEqual(self.bridge.activity([THREAD])[0]['status'], 'unknown')

    def test_opening_activity_only_session_still_loads_saved_prefix(self):
        self.fixture.state['turnsPagination'] = {'hasLoadedOldest': False}
        self.bridge.list();self.bridge.activity([THREAD]);session=self.bridge.live[THREAD]
        with session.condition: self.assertTrue(session.condition.wait_for(lambda: session.connected, timeout=3))
        with patch.object(self.bridge.store, 'history', return_value={**support.state(), 'turns':[{'turnId':'old','status':'completed','items':[{'type':'agentMessage','id':'reply','text':'Saved prefix'}]}]}):
            self.bridge.session(THREAD, background=True)
            with session.condition: self.assertTrue(session.condition.wait_for(lambda: session.saved_view is not None, timeout=2))
        self.assertEqual(session.view()['turns'][0]['id'], 'old')

    def test_cold_activity_session_loads_history_without_waiting_for_subscription_retry(self):
        self.fixture.loaded = False
        self.bridge.list();self.bridge.activity([THREAD]);session=self.bridge.live[THREAD]
        session.retry_at = time.monotonic() + 15
        with patch.object(self.bridge.store, 'history', return_value=support.state()), patch('bridge.app.service.open_in_desktop', side_effect=AssertionError('No navigation')):
            self.bridge.session(THREAD, background=True)
            with session.condition: self.assertTrue(session.condition.wait_for(lambda: session.saved_view is not None, timeout=2))
        self.assertFalse(session.connected)

    def test_thumbnail_metadata_and_preview_variants_are_scoped(self):
        image=self.upload('photo.png',PNG)
        thumb=b'RIFF\x24\x00\x00\x00WEBPVP8 \x14\x00\x00\x00' + b'0'*12
        row=self.bridge.uploads.set_thumb(THREAD,image['id'],thumb,6,4)
        self.assertEqual(row['thumb'],'image/webp');self.assertEqual((row['thumbWidth'],row['thumbHeight']),(6,4))
        preview,variant=self.bridge.uploads.preview(THREAD,image['id'])
        self.assertEqual(variant,'thumb');self.assertEqual(Path(preview['previewPath']).read_bytes(),thumb)
        original,variant=self.bridge.uploads.preview(THREAD,image['id'],'original')
        self.assertEqual(variant,'original');self.assertEqual(Path(original['previewPath']).read_bytes(),PNG)
        with self.assertRaises(ValueError):self.bridge.uploads.set_thumb(THREAD,image['id'],b'not image',6,4)
        with self.assertRaises(ValueError):self.bridge.uploads.set_thumb(THREAD,image['id'],thumb,0,4)
        text=self.upload('report.txt')
        with self.assertRaises(ValueError):self.bridge.uploads.set_thumb(THREAD,text['id'],thumb,6,4)

    def test_thumbnail_with_user_thumb_filename_does_not_replace_original(self):
        original=b'RIFF\x24\x00\x00\x00WEBPVP8 \x14\x00\x00\x00' + b'a'*12
        thumbnail=b'RIFF\x24\x00\x00\x00WEBPVP8 \x14\x00\x00\x00' + b'b'*12
        image=self.upload('thumb.webp',original)
        row=self.bridge.uploads.set_thumb(THREAD,image['id'],thumbnail,6,4)
        row=self.bridge.uploads.get(THREAD,image['id'])
        internal=Path(row['localPath']).parent
        self.assertEqual(internal.name,'internal')
        self.assertEqual((internal/'original.webp').read_bytes(),original)
        self.assertEqual((internal/'thumb.webp').read_bytes(),thumbnail)
        original_preview,variant=self.bridge.uploads.preview(THREAD,image['id'],'original')
        self.assertEqual(variant,'original')
        self.assertEqual(Path(original_preview['previewPath']).read_bytes(),original)

    def test_upload_internal_directory_cannot_escape_upload_root(self):
        thread=str(uuid.uuid4());identifier=str(uuid.uuid4())
        folder=self.bridge.uploads.root/thread/identifier
        folder.mkdir(parents=True)
        outside=self.root/'outside-uploads'
        outside.mkdir()
        folder.rmdir();folder.symlink_to(outside,target_is_directory=True)
        with self.assertRaises(ValueError):
            self.bridge.uploads.put(thread,identifier,'photo.png',PNG)
        self.assertFalse((outside/'internal').exists())

    def test_seven_day_gc_keeps_pending_attachments(self):
        import os,time
        old=self.upload('old.png',PNG);pending=self.upload('pending.txt')
        root=self.bridge.uploads.root
        for identifier in (old['id'],pending['id']):
            meta=root/THREAD/(identifier+'.json');row=json.loads(meta.read_text())
            row['createdAt']=time.time()-8*24*60*60;meta.write_text(json.dumps(row))
        removed=self.bridge.uploads.collect(protected=[pending['id']])
        self.assertEqual(removed,1)
        with self.assertRaises(ValueError):self.bridge.uploads.get(THREAD,old['id'])
        self.assertEqual(self.bridge.uploads.get(THREAD,pending['id'])['id'],pending['id'])

    def test_preview_and_path_mapping_are_scoped_to_uploaded_images(self):
        image = self.upload('photo.png', PNG)
        text = self.upload('report.txt')
        stored = self.bridge.uploads.get(THREAD, image['id'])
        preview,variant=self.bridge.uploads.preview(THREAD, image['id']);self.assertEqual(variant, 'fallback-original');self.assertEqual(preview['image'], 'image/png')
        with self.assertRaises(KeyError):
            self.bridge.uploads.preview(THREAD, text['id'])
        with self.assertRaises(ValueError):
            self.bridge.uploads.preview(str(uuid.uuid4()), image['id'])
        mapped = self.bridge.uploads.by_path(THREAD, [stored['localPath'], '/outside/private.png'])
        self.assertEqual(mapped[str(Path(stored['localPath']).resolve())]['id'], image['id'])

    def test_model_images_embed_and_imageview_activity_render_securely(self):
        image = self.root/'model-preview.png'
        image.write_bytes(PNG)
        uri = image.as_uri()
        session = self.bridge.session(THREAD)
        self.fixture.state['turns'] = [{'turnId': 'turn', 'status': 'completed', 'items': [
            {'id': 'view', 'type': 'imageView', 'path': uri},
            {'id': 'reply', 'type': 'agentMessage',
             'text': 'Preview\n\n![model preview](%s)' % str(image)},
        ]}]
        with session.condition:
            session.state = copy.deepcopy(self.fixture.state)
            session.changed()
        rows = self.bridge.timeline_read(THREAD)['rows']
        self.assertEqual(rows[0]['kind'], 'imageView')
        self.assertEqual(rows[0]['title'], '图片预览')
        self.assertEqual(rows[0]['text'], '')
        self.assertFalse(rows[0]['truncated'])
        self.assertNotIn('path', rows[0]['attachments'][0])
        activity_id = rows[0]['attachments'][0]['desktopId']
        preview, variant = self.bridge.desktop_image_preview(THREAD, activity_id)
        self.assertEqual(variant, 'desktop')
        self.assertEqual(Path(preview['previewPath']), image.resolve())
        files = {item['reference']: item for item in self.bridge.timeline_read(THREAD)['files']}
        self.assertIn(str(image), files)
        resolved = self.bridge.artifact(THREAD, files[str(image)]['id'])
        self.assertEqual(Path(resolved['path']), image.resolve())
        self.assertTrue(resolved['image'])
        self.assertFalse(files[str(image)]['id'].startswith('host-'))
        # Repeated reads reuse the projection after attachment path removal.
        repeated = self.bridge.timeline_read(THREAD)
        self.assertNotIn('path', repeated['rows'][0]['attachments'][0])
        self.assertIn(files[str(image)]['id'], {item['id'] for item in repeated['files']})
        conversation = self.bridge.timeline_read(THREAD, projection='conversation')
        group = next(row for row in conversation['rows'] if row.get('processCursor'))
        process = self.bridge.timeline_read(THREAD, 'process', cursor=group['processCursor'])
        activity = next(row for row in process['rows'] if row['kind'] == 'imageView')
        detail = self.bridge.timeline_read(THREAD, 'detail', cursor=activity['detailCursor'])
        self.assertNotIn('path', detail['attachments'][0])
        self.assertIn(files[str(image)]['id'], {item['id'] for item in detail['files']})
        with session.condition:
            session.state['turns'][0]['items'] = []
            session.changed()
        self.assertFalse(self.bridge.timeline_read(THREAD)['files'])
        with self.assertRaises(KeyError):
            self.bridge.artifact(THREAD, files[str(image)]['id'])

    def test_imageview_uri_and_projected_native_path_keep_literal_percent(self):
        image = self.root / 'image%20one.png'
        nearby = self.root / 'image one.png'
        image.write_bytes(PNG)
        nearby.write_bytes(PNG)
        session = self.bridge.session(THREAD)
        for path in (image.as_uri(), str(image)):
            with self.subTest(path=path):
                with session.condition:
                    session.state = {**self.fixture.state, 'turns': [{'turnId': 'percent', 'status': 'completed',
                        'items': [{'id': 'view', 'type': 'imageView', 'path': path}]}]}
                    session.changed()
                page = self.bridge.timeline_read(THREAD)
                attachment = page['rows'][0]['attachments'][0]
                self.assertNotIn('path', attachment)
                preview, _ = self.bridge.desktop_image_preview(THREAD, attachment['desktopId'])
                self.assertEqual(Path(preview['previewPath']), image.resolve())
                self.assertEqual([f['name'] for f in page['files']], [image.name])
                self.assertEqual(self.bridge.artifact(THREAD, page['files'][0]['id'])['path'], image.resolve())

    def test_first_conversation_process_image_detail_keeps_private_path_hidden(self):
        image = self.root/'lazy-preview.png'
        image.write_bytes(PNG)
        session = self.bridge.session(THREAD)
        with session.condition:
            session.state = {**self.fixture.state, 'turns': [{'turnId': 'lazy', 'status': 'completed',
                'items': [{'id': 'image', 'type': 'imageView', 'path': image.as_uri()}]}]}
            session.changed()
        conversation = self.bridge.timeline_read(THREAD, projection='conversation')
        group = next(row for row in conversation['rows'] if row.get('processCursor'))
        process = self.bridge.timeline_read(THREAD, 'process', cursor=group['processCursor'])
        detail = self.bridge.timeline_read(THREAD, 'detail', cursor=process['rows'][0]['detailCursor'])
        self.assertNotIn('path', detail['attachments'][0])
        self.assertTrue(detail['attachments'][0]['desktopId'])
        self.assertEqual(Path(self.bridge.artifact(THREAD, detail['files'][0]['id'])['path']), image.resolve())

    def test_model_markdown_cannot_leave_roots_but_imageview_can(self):
        import tempfile
        from bridge.features.workspace.files import artifact_paths
        with tempfile.TemporaryDirectory(dir=self.root.parent) as directory:
            outside = Path(directory) / 'desktop-evidence.png'
            outside.write_bytes(PNG)
            workspace = self.root / 'workspace';workspace.mkdir(exist_ok=True)
            codex_home = self.root / 'codex-home';codex_home.mkdir(exist_ok=True)
            markdown = {'cwd': str(workspace), 'turns': [{'items': [
                {'type': 'agentMessage', 'text': f'![outside]({outside})'}]}]}
            self.assertEqual(artifact_paths(markdown, codex_home), {})
            evidence = {'cwd': str(workspace), 'turns': [{'items': [
                {'type': 'agentMessage', 'text': f'![outside]({outside})'},
                {'type': 'ImageView', 'path': outside.as_uri()}]}]}
            rows = artifact_paths(evidence, codex_home)
            self.assertEqual(len(rows), 1)
            self.assertEqual(next(iter(rows.values()))['path'], outside.resolve())

            session = self.bridge.session(THREAD)
            markdown_only = {'turns': [{'items': [{'type': 'agentMessage', 'text': f'![outside]({outside})'}]}]}
            with session.condition:
                session.state = markdown_only;session.changed()
            image_id = hashlib.sha256(str(outside.resolve()).encode('utf-8')).hexdigest()
            with self.assertRaises(KeyError):self.bridge.desktop_image_preview(THREAD, image_id)
            evidence_state = {'turns': [{'items': [{'type': 'ImageView', 'path': outside.as_uri()}]}]}
            with session.condition:
                session.state = evidence_state;session.changed()
            self.assertEqual(Path(self.bridge.desktop_image_preview(THREAD, image_id)[0]['previewPath']), outside.resolve())

    def test_image_reads_follow_visible_saved_prefix_but_not_superseded_turns(self):
        session = self.bridge.session(THREAD)
        workspace = self.root / 'workspace'
        workspace.mkdir(exist_ok=True)
        image = workspace / 'earlier.png'
        image.write_bytes(PNG)
        # Artifact IDs use host-normalized paths. Desktop previews use the resolved path spelling.
        artifact_id = hashlib.sha256(os.path.normcase(str(image.resolve())).encode()).hexdigest()
        identifier = hashlib.sha256(str(image.resolve()).encode()).hexdigest()
        viewed = self.root / 'viewed.png'
        viewed.write_bytes(PNG)
        view_id = hashlib.sha256(str(viewed.resolve()).encode()).hexdigest()
        saved = {'turnId': 'earlier', 'status': 'completed', 'items': [
            {'type': 'userMessage', 'id': 'ask', 'content': [{'type': 'localImage', 'path': str(image)}]},
            {'type': 'ImageView', 'id': 'view', 'path': str(viewed)},
            {'type': 'agentMessage', 'id': 'reply', 'text': f'![earlier]({image})'}]}
        last = {'turnId': 'last', 'status': 'inProgress', 'items': []}
        with session.condition:
            session.state = {'id': THREAD, 'cwd': str(workspace), 'turns': [last],
                             'turnsPagination': {'hasLoadedOldest': False}}
            session.set_history({'id': THREAD, 'cwd': str(workspace), 'turns': [saved, last]})
            session.changed()
        self.assertEqual(self.bridge.artifact(THREAD, artifact_id)['path'], image)
        for key, target in ((identifier, image), (view_id, viewed)):
            self.assertEqual(Path(self.bridge.desktop_image_preview(THREAD, key)[0]['previewPath']), target)
        with session.condition:
            session.state['turns'].insert(0, dict(saved, items=[]))
            session.changed()
        with self.assertRaises(KeyError):
            self.bridge.artifact(THREAD, artifact_id)
        for key in (view_id, identifier):
            with self.assertRaises(KeyError):
                self.bridge.desktop_image_preview(THREAD, key)

    def test_native_attachment_aliases_do_not_duplicate_wrapper_or_transfer(self):
        from bridge.features.sessions.model import attachment_prompt, normalize_item
        path = str(self.root / 'a.png')
        other = str(self.root / 'other' / 'a.png')
        text = attachment_prompt('test', [{'name': 'renamed.png', 'path': path},
                                          {'name': 'a.png', 'path': other}])
        row = normalize_item({'type': 'userMessage', 'content': [
            {'type': 'text', 'text': text}, {'type': 'image', 'path': path}, {'type': 'file', 'path': other},
            {'type': 'localImage', 'path': path, 'name': 'a.png'},
        ]}, retain_transfer_attachments=True)
        for field in ('attachments', '_transferAttachments'):
            self.assertEqual([(item['type'], item['path']) for item in row[field]],
                             [('localImage', path), ('file', other)])

    def test_submission_uses_upload_identity_across_renames_and_repeated_reads(self):
        session = self.bridge.session(THREAD)
        first = self.upload('same.png', PNG)['id']
        second = self.upload('same.png', PNG)['id']
        report = self.upload('report.txt')['id']
        ref = str(self.root / 'report.txt')
        self.bridge.submissions[THREAD + ':mixed'] = {
            'attachments': [first, second, report], 'references': [{'absolutePath': ref}],
            'attachmentNames': ['same.png', 'same.png', 'report.txt', 'report.txt']}
        native = [
            {'type': 'file', 'path': ref, 'name': 'report.txt'},
            {'type': 'image', 'name': 'renamed.png'},
            {'type': 'file', 'path': self.bridge.uploads.get(THREAD, report)['localPath'], 'name': 'original.txt'},
            {'type': 'localImage', 'path': self.bridge.uploads.get(THREAD, second)['localPath']},
            {'type': 'image', 'uploadId': second, 'name': 'same-copy.png'},
        ]
        row = {'role': 'user', 'requestId': 'mixed', 'attachments': native, 'version': 'before'}
        self.bridge._annotate_upload_attachments(session, [row])
        versions = set()
        for _ in range(2):
            self.bridge._merge_submission_attachments(session, [row])
            versions.add(row['version'])
            items = row['attachments']
            self.assertEqual([item.get('uploadId') for item in items], [first, second, None, None])
            self.assertEqual([item['name'] for item in items], ['same.png', 'same.png', 'report.txt', 'report.txt'])
            self.assertEqual(items[-1]['path'], ref)
        self.assertEqual(len(versions), 1)
        self.assertNotIn('before', versions)

    def test_submission_preserves_distinct_files_and_legacy_name_occurrences(self):
        session = self.bridge.session(THREAD)
        old = {'role': 'user', 'requestId': 'old', 'attachments': [{'type': 'file', 'name': 'a.txt'}]}
        self.bridge.submissions[THREAD + ':old'] = {'attachmentNames': ['a.txt', 'a.txt']}
        foreign = {'role': 'user', 'requestId': 'other', 'attachments': [
            {'type': 'localImage', 'name': 'a.png', 'desktopId': 'unrelated'}
        ]}
        identifier = self.upload('a.png', PNG)['id']
        self.bridge.submissions[THREAD + ':other'] = {'attachments': [identifier], 'attachmentNames': ['a.png']}
        for _ in range(2):
            self.bridge._merge_submission_attachments(session, [old, foreign])
            self.assertEqual(len(old['attachments']), 2)
            self.assertEqual([item.get('uploadId') for item in foreign['attachments']], [identifier, None])

    def test_upload_and_inline_copy_are_one_choice_per_message(self):
        from bridge.features.sessions.model import normalize_item
        session = self.bridge.session(THREAD)
        identifier = self.upload('photo.png', PNG)['id']
        item = {'type': 'input_image', 'image_url': 'data:image/png;base64,' + base64.b64encode(PNG).decode()}
        rows = []
        for request in ('first', 'second'):
            self.bridge.submissions[THREAD + ':' + request] = {
                'attachments': [identifier], 'attachmentNames': ['photo.png']}
            rows.append(normalize_item({'type': 'userMessage', 'clientId': request, 'content': [item]}))
        self.bridge._merge_submission_attachments(session, rows)
        for row in rows:
            self.assertEqual([a.get('uploadId') for a in row['attachments']], [identifier])

    def test_timeline_annotates_only_ledger_image_attachments(self):
        image = self.upload('photo.png', PNG)
        stored = self.bridge.uploads.get(THREAD, image['id'])
        desktop_image = self.root/'desktop-image.png'
        desktop_image.write_bytes(PNG)
        session = self.bridge.session(THREAD)
        self.fixture.state['turns'] = [{'turnId': 'turn', 'status': 'completed', 'items': [
            {'id': 'message', 'type': 'userMessage', 'clientId': 'upload-submission', 'content': [
                {'type': 'text', 'text': 'Read this'},
                {'type': 'localImage', 'path': stored['localPath']},
                {'type': 'localImage', 'path': str(desktop_image)},
            ]}, {'id': 'reply', 'type': 'agentMessage', 'text': 'Reply'},
            {'id': 'steer', 'type': 'steeringUserMessage', 'client_id': 'steer-submission', 'input': [
                {'type': 'text', 'text': 'Steer'},
            ]}]}]
        with session.condition:
            session.state = copy.deepcopy(self.fixture.state)
            session.changed()
        row = self.bridge.timeline_read(THREAD)['rows'][0]
        self.assertEqual(row['attachments'][0]['uploadId'], image['id'])
        self.assertEqual(row['attachments'][0]['mime'], 'image/png')
        self.assertEqual(row['attachments'][0]['name'], 'photo.png')
        self.assertNotIn('uploadId', row['attachments'][1])
        self.assertIn('desktopId', row['attachments'][1])
        desktop_id=row['attachments'][1]['desktopId']
        preview,variant=self.bridge.desktop_image_preview(THREAD,desktop_id)
        self.assertEqual(variant,'desktop');self.assertEqual(preview['previewMime'],'image/png')
        self.assertEqual(Path(preview['previewPath']).read_bytes(),PNG)
        for attachment in row['attachments']:
            self.assertNotIn('path', attachment)
        self.bridge.submissions[THREAD+':upload-submission'] = {
            'attachmentNames': ['photo.png', 'report.txt'], 'at': 1, 'status': 'accepted', 'text': 'Read this',
        }
        self.bridge.submissions[THREAD+':steer-submission'] = {
            'attachmentNames': ['steer.txt'], 'at': 2, 'status': 'accepted', 'text': 'Steer',
        }
        row = self.bridge.timeline_read(THREAD)['rows'][0]
        self.assertEqual([item.get('name') for item in row['attachments']], ['photo.png', 'desktop-image.png', 'report.txt'])
        self.assertEqual(self.bridge.timeline_read(THREAD)['rows'][1].get('attachments'), None)
        steer_row = self.bridge.timeline_read(THREAD)['rows'][2]
        self.assertEqual([item.get('name') for item in steer_row['attachments']], ['steer.txt'])


class UploadHttpTests(unittest.TestCase):
    setUpClass = classmethod(support.HttpTests.setUpClass.__func__)
    setUp = support.HttpTests.setUp
    tearDown = support.HttpTests.tearDown
    request = support.HttpTests.request
    login = support.HttpTests.login

    def raw(self, headers):
        conn = http.client.HTTPConnection('127.0.0.1', self.port, timeout=3)
        self.addCleanup(conn.close)
        conn.request('POST', '/api/sessions/'+THREAD+'/uploads?id='+str(uuid.uuid4())+'&name=image.png', body=PNG, headers={'Origin':self.origin,'Content-Type':'application/octet-stream', **headers})
        response=conn.getresponse();return response.status,json.loads(response.read())

    def test_raw_binary_upload_requires_login_csrf_and_preserves_bytes(self):
        received=[]
        self.server.bridge.upload=lambda *args: received.append(args) or {'id':args[1],'name':args[2],'size':len(args[3]),'image':'image/png'}
        self.assertEqual(self.raw({})[0],401)
        credentials=self.login()
        self.assertEqual(self.raw({'Cookie':credentials['Cookie']})[0],403)
        status,result=self.raw(credentials)
        self.assertEqual(status,200);self.assertEqual(result['size'],len(PNG));self.assertEqual(received[0][-1],PNG)
        self.assertEqual(len(received),1)

    def preview(self, path, headers):
        conn = http.client.HTTPConnection('127.0.0.1', self.port, timeout=3)
        self.addCleanup(conn.close)
        conn.request('GET', path, headers=headers)
        response=conn.getresponse()
        return response.status, dict(response.getheaders()), response.read()

    def test_upload_preview_requires_login_and_serves_only_images(self):
        import tempfile
        with tempfile.TemporaryDirectory(dir=str(Path('.tmp').resolve())) as directory:
            image_path=Path(directory)/'photo.png';image_path.write_bytes(PNG)
            image_id=str(uuid.uuid4());text_id=str(uuid.uuid4())
            def preview_bridge(thread, identifier, variant='thumb'):
                if identifier != image_id:
                    raise KeyError('preview is image-only')
                return {'id':image_id,'name':'photo.png','image':'image/png','localPath':str(image_path),'previewPath':str(image_path),'previewMime':'image/png','previewSha256':'png'}, 'original'
            self.server.bridge.upload_preview=preview_bridge
            path='/api/sessions/'+THREAD+'/uploads/'
            credentials=self.login()
            self.assertEqual(self.preview(path+image_id+'/preview', {})[0], 401)
            status, headers, body = self.preview(path+image_id+'/preview', credentials)
            self.assertEqual(status,200);self.assertEqual(hashlib.sha256(body).hexdigest(),hashlib.sha256(PNG).hexdigest())
            self.assertEqual(headers['Content-Type'],'image/png')
            self.assertEqual(headers['X-Content-Type-Options'],'nosniff')
            self.assertIn("filename*=UTF-8''photo.png", headers['Content-Disposition'])
            self.assertEqual(self.preview(path+text_id+'/preview', credentials)[0],404)

    def test_desktop_image_preview_requires_login_and_serves_exact_file(self):
        import tempfile
        with tempfile.TemporaryDirectory(dir=str(Path('.tmp').resolve())) as directory:
            image_path=Path(directory)/'desktop.png';image_path.write_bytes(PNG)
            image_id=hashlib.sha256(str(image_path.resolve()).encode()).hexdigest()
            def preview_bridge(thread,identifier):
                if identifier != image_id:raise KeyError('missing desktop image')
                return {'name':'desktop.png','previewPath':str(image_path),'previewMime':'image/png','previewSha256':'png'},'desktop'
            self.server.bridge.desktop_image_preview=preview_bridge
            path='/api/sessions/'+THREAD+'/desktop-images/'+image_id
            credentials=self.login()
            self.assertEqual(self.preview(path,{})[0],401)
            status,headers,body=self.preview(path,credentials)
            self.assertEqual(status,200);self.assertEqual(body,PNG);self.assertEqual(headers['Content-Type'],'image/png')
            self.assertIn('private',headers['Cache-Control']);self.assertIn('immutable',headers['Cache-Control'])
            self.assertEqual(self.preview(path.replace(image_id,'0'*64),credentials)[0],404)

    def test_inline_tool_image_uses_authenticated_image_route_and_etag(self):
        identifier = hashlib.sha256(PNG).hexdigest()
        self.server.bridge.desktop_image_preview = lambda *args: ({
            'previewBytes': PNG, 'previewMime': 'image/png',
            'previewSha256': identifier, 'name': 'Image 1.png'}, 'tool')
        path = '/api/sessions/' + THREAD + '/desktop-images/' + identifier
        self.assertEqual(self.preview(path, {})[0], 401)
        credentials = self.login()
        status, headers, body = self.preview(path, credentials)
        self.assertEqual((status, body), (200, PNG))
        self.assertEqual(headers['Content-Type'], 'image/png')
        self.assertEqual(headers['X-Content-Type-Options'], 'nosniff')
        self.assertEqual(self.preview(path, {**credentials, 'If-None-Match': headers['ETag']})[0], 304)

    def upload_preview(self,path,headers,data=None,method='GET'):
        conn=http.client.HTTPConnection('127.0.0.1',self.port,timeout=3);self.addCleanup(conn.close)
        conn.request(method,path,body=data,headers=headers)
        response=conn.getresponse();return response.status,dict(response.getheaders()),response.read()

    def test_thumbnail_upload_and_cached_preview_require_auth(self):
        import tempfile
        with tempfile.TemporaryDirectory(dir=str(Path('.tmp').resolve())) as directory:
            image_path=Path(directory)/'photo.png';image_path.write_bytes(PNG)
            thumb_path=Path(directory)/'thumb.webp';thumb_path.write_bytes(b'RIFF\x24\x00\x00\x00WEBPVP8 \x14\x00\x00\x00'+b'0'*12)
            image_id=str(uuid.uuid4())
            self.server.bridge.upload=lambda *args: {'id':args[1],'name':args[2],'size':len(args[3]),'image':'image/png'}
            self.server.bridge.upload_thumb=lambda *args: {'id':args[1],'thumb':'image/webp','thumbWidth':args[3],'thumbHeight':args[4]}
            def fallback_bridge(thread,identifier,variant='thumb'):
                if identifier != image_id:raise KeyError('preview is image-only')
                return {'id':image_id,'name':'photo.png','image':'image/png','previewPath':str(image_path),'previewMime':'image/png','previewSha256':'original'}, 'fallback-original'
            def preview_bridge(thread,identifier,variant='thumb'):
                if identifier != image_id:
                    raise KeyError('preview is image-only')
                if variant == 'original':
                    return {'id':image_id,'name':'photo.png','image':'image/png','previewPath':str(image_path),'previewMime':'image/png','previewSha256':'original'}, 'original'
                return {'id':image_id,'name':'photo.png','image':'image/png','previewPath':str(thumb_path),'previewMime':'image/webp','previewSha256':'thumb'}, 'thumb'
            self.server.bridge.upload_preview=preview_bridge
            thumb=b'RIFF\x24\x00\x00\x00WEBPVP8 \x14\x00\x00\x00'+b'0'*12
            path='/api/sessions/'+THREAD+'/uploads/'+image_id+'/thumb?width=6&height=4'
            headers={'Origin':self.origin,'Content-Type':'image/webp'}
            self.assertEqual(self.upload_preview(path,{},method='POST')[0],403)
            credentials=self.login()
            fallback='/api/sessions/'+THREAD+'/uploads/'+image_id+'/preview'
            self.server.bridge.upload_preview=fallback_bridge
            status,headers,body=self.upload_preview(fallback,credentials)
            self.assertEqual(status,200);self.assertEqual(body,PNG)
            self.assertEqual(headers['X-Preview-Variant'],'fallback-original')
            self.assertEqual(headers['Cache-Control'],'private, no-store')
            self.server.bridge.upload_preview=preview_bridge
            status,_,body=self.upload_preview(path,{**credentials,'Origin':self.origin,'Content-Type':'image/webp'},data=thumb,method='POST')
            self.assertEqual(status,200);self.assertEqual(json.loads(body)['thumb'],'image/webp')
            preview='/api/sessions/'+THREAD+'/uploads/'+image_id+'/preview'
            status,headers,body=self.upload_preview(preview,credentials)
            self.assertEqual(status,200);self.assertEqual(headers['Content-Type'],'image/webp');self.assertEqual(hashlib.sha256(body).hexdigest(),hashlib.sha256(thumb).hexdigest())
            self.assertIn('private',headers['Cache-Control']);self.assertIn('immutable',headers['Cache-Control'])
            etag=headers['ETag'];status,headers,body=self.upload_preview(preview,{**credentials,'If-None-Match':etag})
            self.assertEqual(status,304);self.assertEqual(body,b'')
            original=preview+'?variant=original'
            status,headers,body=self.upload_preview(original,credentials)
            self.assertEqual(status,200);self.assertEqual(headers['Content-Type'],'image/png');self.assertEqual(body,PNG)
            status,headers,body=self.upload_preview(preview+'?download=1&variant=thumb',credentials)
            self.assertEqual(status,200);self.assertEqual(body,PNG)
            self.assertEqual(headers['X-Preview-Variant'],'original')
            self.assertTrue(headers['Content-Disposition'].startswith('attachment;'))
            self.assertEqual(headers['Cache-Control'],'private, no-store')

class UploadBoundaryRegressions(unittest.TestCase):
    setUp = support.IntegrationTests.setUp
    tearDown = support.IntegrationTests.tearDown

    def test_desktop_only_image_gets_preview_and_no_disk_path(self):
        session=self.bridge.session(THREAD)
        path=self.root/'desktop.png';path.write_bytes(PNG)
        rows=[{'attachments':[{'type':'localImage','path':str(path)}]}]
        self.bridge._annotate_upload_attachments(session,rows)
        attachment=rows[0]['attachments'][0]
        self.assertEqual(attachment['name'],'desktop.png')
        self.assertIn('desktopId',attachment);self.assertNotIn('path',attachment)

    def test_upload_directory_symlink_cannot_escape_on_read(self):
        upload=self.bridge.upload(THREAD,str(uuid.uuid4()),'image.png',PNG)
        folder=self.bridge.uploads.root/THREAD/upload['id']
        outside=self.root/'outside';folder.rename(outside)
        try:folder.symlink_to(outside,target_is_directory=True)
        except OSError:self.skipTest('symlinks unavailable')
        with self.assertRaises(ValueError):self.bridge.uploads.preview(THREAD,upload['id'])
