import unittest

from bridge.clients.antigravity.cli_session import AntigravityCli


class ModelCollisions(unittest.TestCase):
    def test_new_effort_follows_an_explicit_model_group_and_matching_native_id(self):
        cli = AntigravityCli()
        rows = [{'modelId': 'gemini-' + effort, 'label': 'Gemini (' + effort + ')',
                 'modelOrAlias': {'model': native}} for effort, native in
                [('high', 'MODEL_HIGH'), ('future-7', 'MODEL_NEW')]]
        rows.append({'modelId': 'gemini-preview', 'label': 'Gemini (Preview)', 'modelOrAlias': {'model': 'MODEL_OTHER'}})
        data = {'clientModelConfigs': rows, 'groupedModels': {'gemini': {'defaultThinkingSuffix': 'future-7'}}}
        catalog = cli._build_catalog_from_status({'cascadeModelConfigData': data})
        self.assertEqual([row['id'] for row in catalog['models']], ['gemini', 'gemini-preview'])
        self.assertEqual(catalog['models'][0]['efforts'], ['high', 'future-7'])
        self.assertEqual(catalog['models'][0]['defaultEffort'], 'future-7')
        self.assertEqual(cli._resolve_from_catalog('gemini', 'future-7', catalog)[0], 'MODEL_NEW')
        del data['groupedModels']
        flat = cli._build_catalog_from_status({'cascadeModelConfigData': data})
        self.assertEqual(cli._resolve_from_catalog('gemini-future-7', None, flat)[0], 'MODEL_NEW')

    def test_same_label_and_effort_preserve_each_native_model(self):
        cli = AntigravityCli()
        status = {'cascadeModelConfigData': {'clientModelConfigs': [
            {'modelId': 'opaque-a', 'label': 'Example (high)', 'modelOrAlias': {'model': 'MODEL_A'}},
            {'modelId': 'opaque-b', 'label': 'Example (high)', 'modelOrAlias': {'model': 'MODEL_B'}},
            {'modelId': 'opaque-c', 'label': 'Example (low)', 'modelOrAlias': {'model': 'MODEL_C'}},
        ]}}
        for rows in (status['cascadeModelConfigData']['clientModelConfigs'],
                     list(reversed(status['cascadeModelConfigData']['clientModelConfigs']))):
            with self.subTest(order=[row['modelId'] for row in rows]):
                catalog = cli._build_catalog_from_status({'cascadeModelConfigData': {'clientModelConfigs': rows}})
                self.assertEqual({row['id'] for row in catalog['models']}, {'opaque-a', 'opaque-b', 'opaque-c'})
                for original in rows:
                    native, canonical, effort, _ = cli._resolve_from_catalog(original['modelId'], None, catalog)
                    self.assertEqual(native, original['modelOrAlias']['model'])
                    self.assertEqual(canonical, original['modelId'])
                    self.assertEqual(effort, '')

    def test_unambiguous_efforts_still_group(self):
        cli = AntigravityCli()
        rows = [{'modelId': f'opaque-{effort}', 'label': f'Example ({effort})',
                 'modelOrAlias': {'model': 'MODEL_' + effort.upper()}} for effort in ('low', 'high')]
        catalog = cli._build_catalog_from_status({'cascadeModelConfigData': {'clientModelConfigs': rows}})
        self.assertEqual(len(catalog['models']), 1)
        self.assertEqual(catalog['models'][0]['efforts'], ['low', 'high'])

    def test_legacy_flat_catalog_preserves_native_orchestrator_selection(self):
        cli = AntigravityCli()
        rows = [
            {'modelId': 'simple-model', 'label': 'Simple Model',
             'modelOrAlias': {'model': 'MODEL_SIMPLE'}},
            {'modelId': 'legacy-orchestrator', 'label': 'Orchestrator (Legacy Planner)',
             'modelOrAlias': {'model': 'MODEL_LEGACY_ORCH'}},
        ]
        catalog = cli._build_catalog_from_status({'cascadeModelConfigData': {'clientModelConfigs': rows}})
        self.assertEqual({row['id'] for row in catalog['models']}, {row['modelId'] for row in rows})
        for row in rows:
            native, canonical, effort, _ = cli._resolve_from_catalog(row['modelId'], None, catalog)
            self.assertEqual((native, canonical, effort), (row['modelOrAlias']['model'], row['modelId'], ''))

    def test_unmatched_native_orchestrator_is_not_retired_by_group_labels(self):
        rows = [
            {'modelId': 'base', 'label': 'Renamed Base', 'modelOrAlias': {'model': 'MODEL_BASE'}},
            {'modelId': 'legacy-orchestrator', 'label': 'Orchestrator (Independent)',
             'modelOrAlias': {'model': 'MODEL_NATIVE'}},
        ]
        cli = AntigravityCli()
        data = {'clientModelConfigs': rows, 'groupedModels': {'base': {'displayName': 'Renamed Base'}}}
        self.assertEqual({r['id'] for r in cli._build_catalog_from_status({'cascadeModelConfigData': data})['models']},
                         {'base', 'legacy-orchestrator'})
        data['deprecatedModelReplacements'] = {'legacy-orchestrator': {
            'newModelId': 'base', 'oldModelEnum': 'MODEL_WRONG', 'newModelEnum': 'MODEL_BASE'}}
        self.assertEqual(len(cli._build_catalog_from_status({'cascadeModelConfigData': data})['models']), 2)
        data['deprecatedModelReplacements']['legacy-orchestrator']['oldModelEnum'] = 'MODEL_NATIVE'
        self.assertEqual([r['id'] for r in cli._build_catalog_from_status({'cascadeModelConfigData': data})['models']], ['base'])

    def test_descriptions_and_order_cannot_create_execution_authority(self):
        from test_antigravity_238_orchestrator import _sample_238_status
        cli = AntigravityCli()
        status = _sample_238_status(include_argon=False)
        rows = status['cascadeModelConfigData']['clientModelConfigs']
        rows.insert(0, {'modelId': 'decoy-high', 'label': 'Decoy (High)',
                        'modelOrAlias': {'model': 'MODEL_DECOY'}, 'tagDescription': 'execution'})
        for catalog_rows in (rows, list(reversed(rows))):
            data = {**status['cascadeModelConfigData'], 'clientModelConfigs': catalog_rows}
            catalog = cli._build_catalog_from_status({'cascadeModelConfigData': data})
            self.assertFalse(any(r['id'].startswith('orchestrator:') for r in catalog['models']))
            native, selected, effort, _ = cli._resolve_from_catalog('gemini-pro-orchestrator-neon', None, catalog)
            self.assertEqual((native, selected, effort), ('MODEL_PLACEHOLDER_M537', 'gemini-pro-orchestrator-neon', ''))

    def test_group_default_uses_declared_thinking_suffix(self):
        rows = [{'modelId': 'native-' + effort, 'label': 'Native (' + effort + ')',
                 'modelOrAlias': {'model': 'MODEL_' + effort.upper()}} for effort in ('low', 'medium', 'high')]
        data = {'clientModelConfigs': rows, 'groupedModels': {'native': {'defaultThinkingSuffix': 'high'}}}
        catalog = AntigravityCli()._build_catalog_from_status({'cascadeModelConfigData': data})
        self.assertEqual(catalog['models'][0]['defaultEffort'], 'high')

    def test_unknown_optional_metadata_preserves_native_choices(self):
        rows = [{'modelId': 'native-' + effort, 'label': 'Native (' + effort + ')',
                 'modelOrAlias': {'model': 'MODEL_' + effort.upper()}} for effort in ('low', 'high')]
        for unknown in ([], {}, False, None):
            with self.subTest(value=unknown):
                data = {'clientModelConfigs': rows,
                        'groupedModels': {'native': {'defaultThinkingSuffix': unknown}},
                        'deprecatedModelReplacements': {'native-low': {
                            'oldModelEnum': 'MODEL_LOW', 'newModelId': unknown, 'newModelEnum': unknown}}}
                cli = AntigravityCli()
                catalog = cli._build_catalog_from_status({'cascadeModelConfigData': data})
                self.assertEqual(catalog['models'][0]['efforts'], ['low', 'high'])
                self.assertEqual(cli._resolve_from_catalog('native-low', None, catalog)[0], 'MODEL_LOW')

    def test_malformed_native_enum_does_not_break_other_models(self):
        valid = {'modelId': 'native', 'label': 'Native', 'modelOrAlias': {'model': 'MODEL_NATIVE'}}
        for invalid in (['MODEL_BAD'], {'model': 'MODEL_BAD'}, True, 3, '   '):
            with self.subTest(enum=invalid):
                rows = [valid, {'modelId': 'broken', 'modelOrAlias': {'model': invalid}}]
                cli = AntigravityCli()
                catalog = cli._build_catalog_from_status({'cascadeModelConfigData': {'clientModelConfigs': rows}})
                self.assertEqual([m['id'] for m in catalog['models']], ['native'])
                self.assertEqual(cli._resolve_from_catalog('native', None, catalog)[0], 'MODEL_NATIVE')
