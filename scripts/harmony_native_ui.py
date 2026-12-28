"""Adapt the existing mobile artwork, palette and strings; never redraw them in ArkUI."""
import json
import re
import shutil
import xml.etree.ElementTree as ET
from pathlib import Path


def prepare(root: Path, destination: Path):
    ui = destination / 'ui'
    ui.mkdir(parents=True, exist_ok=True)
    android = root / 'mobile/android'
    namespace = '{http://schemas.android.com/apk/res/android}'
    icons = {'computer': 'ic_computer', 'bell': 'ic_bell', 'settings': 'ic_settings',
             'cloud': 'ic_cloud', 'more': 'ic_more', 'chevron': 'ic_chevron_right',
             'refresh': 'ic_menu_refresh_cw', 'appearance': 'ic_menu_palette',
             'user': 'ic_menu_user_round', 'eye': 'ic_menu_eye', 'eye-off': 'ic_menu_eye_off'}
    for mode, folder in [('light', 'values'), ('dark', 'values-night')]:
        palette = {row.attrib['name'].removeprefix('settings_'): row.text
                   for row in ET.parse(android / 'res' / folder / 'colors.xml').getroot()}
        (ui / f'{mode}.json').write_text(json.dumps(palette), encoding='utf-8')
        target = ui / mode
        target.mkdir(exist_ok=True)
        for name, file in icons.items():
            vector = ET.parse(android / 'res/drawable' / (file + '.xml')).getroot()
            svg = ET.Element('svg', xmlns='http://www.w3.org/2000/svg', viewBox='0 0 ' +
                             vector.attrib[namespace+'viewportWidth']+' '+vector.attrib[namespace+'viewportHeight'])
            for row in vector:
                attrs = {'d': row.attrib[namespace+'pathData'], 'fill': 'none'}
                if row.get(namespace+'fillColor', '#00000000') != '#00000000':
                    attrs['fill'] = palette['surface'] if name == 'settings' else palette['text']
                if namespace+'strokeColor' in row.attrib:
                    attrs.update(stroke=palette['text'])
                for source, output in [('strokeWidth', 'stroke-width'), ('strokeLineCap', 'stroke-linecap'), ('strokeLineJoin', 'stroke-linejoin')]:
                    if namespace+source in row.attrib:
                        attrs[output] = row.attrib[namespace+source]
                ET.SubElement(svg, 'path', attrs)
            ET.ElementTree(svg).write(target / (name+'.svg'), encoding='utf-8')
        for name, data in {'back':'M12 5l-7 7 7 7M5 12h14', 'close':'M6 6l12 12M6 18 18 6',
                           'plus':'M12 4v16M4 12h16', 'history':'M4 7v5h5M4 12a8 8 0 1 1 2 5M12 7v5l3 2'}.items():
            (target / (name+'.svg')).write_text('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="'+data+'" fill="none" stroke="'+palette['text']+'" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>')
        shutil.copyfile(root / ('web/icon-ui-dark.png' if mode == 'dark' else 'web/icon-ui.png'), target / 'brand.png')
    java = (android / 'src/io/github/try2love/codexbridge/MobileStrings.java').read_text()
    strings = {json.loads(a): json.loads(b) for a,b in re.findall(r'values\.put\(("(?:[^"\\]|\\.)*"),("(?:[^"\\]|\\.)*")\)', java)}
    extra = json.loads((root / 'mobile/harmony/entry/src/main/resources/rawfile/native-en.json').read_text())
    strings = {**extra, **strings}
    (ui / 'en.json').write_text(json.dumps(strings, ensure_ascii=False), encoding='utf-8')
    for provider in ('codex', 'claude', 'deepseek', 'zcode', 'antigravity'):
        shutil.copyfile(root / 'web/client-icons' / (provider+'.png'), ui / (provider+'.png'))
