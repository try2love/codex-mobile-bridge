import os
import tempfile
import unittest
from pathlib import Path
from bridge.features.workspace.files import artifact_paths, reference_path, workspace_relative_path, workspace_references


class ArtifactCompatibilityTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1] / '.tmp')
        self.root = Path(self.temp.name).resolve()
        self.project = self.root / 'project'
        self.project.mkdir()

    def tearDown(self):
        self.temp.cleanup()

    def artifacts(self, references):
        return artifact_paths({'cwd': str(self.project), 'turns': [{'items': [{
            'type': 'agentMessage', 'text': '\n'.join('[file](<' + ref + '>)' for ref in references)}]}]}, None)

    def test_native_user_attachment_uses_exact_path_and_never_grants_outside_file(self):
        inside = self.project / '志愿者信息统计.xlsx'
        inside.write_bytes(b'synthetic sheet')
        outside = self.root / inside.name
        outside.write_bytes(b'outside project')
        wrapper = ('# Files mentioned by the user:\n\n## sheet: ' + str(inside) +
                   '\n## same name: ' + str(outside) + '\n\n## My request:\nTest')
        state = {'cwd': str(self.project), 'turns': [{'items': [{'type': 'userMessage',
                 'content': [{'type': 'text', 'text': wrapper}]}]}]}
        files = artifact_paths(state, None)
        self.assertEqual(len(files), 1)
        self.assertEqual(next(iter(files.values()))['references'], [str(inside)])
        inside.unlink()
        self.assertEqual(artifact_paths(state, None), {})

    def test_file_aliases_share_one_id_without_granting_external_files(self):
        file = self.project / 'report space.pdf'
        file.write_bytes(b'pdf fixture')
        outside = self.root / 'outside.pdf'
        outside.write_bytes(b'private fixture')
        references = [str(file), file.as_uri()]
        files = self.artifacts(references + [str(outside), outside.as_uri()])
        self.assertEqual(len(files), 1)
        artifact = next(iter(files.values()))
        self.assertEqual(set(artifact['references']), set(references))
        messages = [{'role': 'assistant', 'text': ' '.join('[file](<' + ref + '>)' for ref in references)}]
        self.assertEqual(set(workspace_references(messages, str(self.project))[0]['references']), set(references))
        self.assertEqual(workspace_relative_path(file, self.project), 'report space.pdf')
        self.assertIsNone(workspace_relative_path(outside, self.project))
        link = self.project / 'link.pdf'
        link.symlink_to(outside)
        self.assertEqual(self.artifacts([str(link)]), {})

    def test_file_uri_decodes_once_and_keeps_distinct_file_names(self):
        from bridge.features.sessions.model import normalize_item
        literal = self.project / '图%20片.png'
        space = self.project / '图 片.png'
        for file in (literal, space):
            file.write_bytes(b'fixture')
            self.assertEqual(reference_path(file.as_uri()), file)
            image = normalize_item({'type': 'imageView', 'path': file.as_uri()})
            self.assertEqual(image['attachments'][0]['path'], str(file))
        self.assertEqual({item['path'] for item in self.artifacts([literal.as_uri(), space.as_uri()]).values()},
                         {literal, space})
        self.assertIsNone(reference_path('file://server/share/report.txt'))

    def test_host_actions_match_file_uri_rules_without_network_or_parent_aliases(self):
        from bridge.features.workspace.files import host_file_links
        from bridge.features.workspace.paths import file_uri_path
        for bad in ['file:///c:/foo%2fbar', 'file:///c:/foo%5cbar', 'file:///c:/foo:bar',
                    'file://server/../share', 'file:////server/share', 'file://./share/file',
                    'file:///C:/%2e%2e/foo', 'file://server/share:stream/file', 'file:///c:/%00foo']:
            with self.subTest(uri=bad):
                self.assertIsNone(file_uri_path(bad, windows=True, allow_unc=True))
        refs = ['file:///q%3A/a%2520b', 'file:///q%3A/a%20b', 'file://server/share/file',
                'file:///q:/folder%5creport', 'file:///q:/folder/../report']
        links = host_file_links({'cwd': 'Q:/dir', 'turns': [{'items': [{
            'type': 'agentMessage', 'text': '\n'.join('[file](<' + ref + '>)' for ref in refs)}]}]})
        self.assertEqual({row['path'] for row in links}, {'q:/a%20b', 'q:/a b'})

    @unittest.skipUnless(os.name == 'nt', 'Windows path semantics')
    def test_windows_drive_and_extended_workspace_aliases(self):
        file = self.project / 'report.pdf'
        file.write_bytes(b'fixture')
        references = [str(file), file.as_posix(), '/' + file.as_posix(), file.as_uri()]
        for reference in references:
            self.assertEqual(reference_path(reference).resolve(), file)
        files = self.artifacts(references)
        self.assertEqual(len(files), 1)
        self.assertEqual(set(next(iter(files.values()))['references']), set(references))
        self.assertEqual(workspace_relative_path(file, '\\\\?\\' + str(self.project)), 'report.pdf')
        messages = [{'role': 'assistant', 'text': '[file](<' + str(file) + '>)'}]
        self.assertEqual(workspace_references(messages, '\\\\?\\' + str(self.project))[0]['path'], 'report.pdf')

    @unittest.skipIf(os.name == 'nt', 'POSIX path semantics')
    def test_posix_backslash_names_and_case_are_preserved(self):
        file = self.project / 'Report\\name.txt'
        file.write_bytes(b'fixture')
        self.assertEqual(reference_path(str(file)), file)
        self.assertEqual(workspace_relative_path(file, self.project), file.name)
