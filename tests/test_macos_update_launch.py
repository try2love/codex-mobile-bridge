"""A version switch must not execute the destination's incompatible supervisor."""
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

from bridge.features.updates import gateway


class MacUpdateLaunchTests(unittest.TestCase):
    def setUp(self):
        root = Path(__file__).resolve().parents[1]/'.tmp'
        root.mkdir(exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(dir=root)
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name).resolve()
        self.target = self.root/'Bridge.app'
        self.transaction = self.root/'.cmb-update-fixture'
        self.helper = self.transaction/'helper/_internal/client-helpers/update-launcher'
        self.helper.parent.mkdir(parents=True)
        self.helper.write_bytes(b'current-compatible-helper')
        self.plan = {'dataDir': str(self.root/'data'), 'token': 'fixture-token'}

    def test_version_switch_uses_current_transaction_supervisor_and_preserves_receipts(self):
        child = Mock(pid=42001)
        with patch.object(gateway.sys, 'platform', 'darwin'), \
                patch.object(gateway.subprocess, 'Popen', return_value=child) as spawn:
            self.assertIs(gateway.launch_app(self.target, self.transaction, self.plan), child)
        args, kwargs = spawn.call_args
        self.assertEqual(args[0], [str(self.helper), str(self.target), str(self.transaction)])
        self.assertEqual(kwargs['env']['CMB_UPDATE_TOKEN'], self.plan['token'])
        self.assertEqual(kwargs['env']['CMB_UPDATE_DATA_DIR'], self.plan['dataDir'])
        self.assertNotIn('CMB_UPDATE_LAUNCHER_PID', kwargs['env'])
        self.assertEqual(json.loads((self.transaction/'launched.json').read_text()), {'pid': child.pid})

    @unittest.skipIf(os.name == 'nt', 'Mac symlink boundary')
    def test_missing_or_external_supervisor_cannot_fall_back_to_the_old_package(self):
        self.helper.unlink()
        with patch.object(gateway.sys, 'platform', 'darwin'), patch.object(gateway.subprocess, 'Popen') as spawn:
            with self.assertRaisesRegex(ValueError, '启动助手'):
                gateway.launch_app(self.target, self.transaction, self.plan)
            outside = self.root/'outside'
            outside.write_bytes(b'foreign-helper')
            self.helper.symlink_to(outside)
            with self.assertRaisesRegex(ValueError, '启动助手'):
                gateway.launch_app(self.target, self.transaction, self.plan)
            spawn.assert_not_called()

    def test_failure_recovery_and_other_platforms_keep_their_existing_launch_contract(self):
        for platform, acknowledge in (('darwin', False), ('win32', True), ('linux', True)):
            with self.subTest(platform=platform, acknowledge=acknowledge), \
                    patch.object(gateway.sys, 'platform', platform), \
                    patch.object(gateway.subprocess, 'Popen', return_value=Mock(pid=42001)) as spawn:
                gateway.launch_app(self.target, self.transaction, self.plan, acknowledge=acknowledge)
                self.assertEqual(spawn.call_args.args[0], [str(gateway.locations(self.target)[0])])
                if not acknowledge:
                    self.assertNotIn('CMB_UPDATE_TOKEN', spawn.call_args.kwargs['env'])
