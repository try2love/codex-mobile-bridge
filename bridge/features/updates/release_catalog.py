"""Release identity and platform assets shared by all gateway and phone update paths."""
import re

REPO = 'https://github.com/try2love/codex-mobile-bridge'
API = 'https://api.github.com/repos/try2love/codex-mobile-bridge/releases?per_page=100'
MAX_SIZE = 512 * 1024 * 1024
MAX_METADATA = 4 * 1024 * 1024
PLATFORM_ASSETS = {'Android': 'Android.apk', 'iOS': 'iOS-source.zip', 'HarmonyOS': 'HarmonyOS-unsigned.hap'}


def version_key(value):
    match = re.fullmatch(r'(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-(alpha|beta|preview|rc)\.(0|[1-9]\d*))?', value if isinstance(value, str) and len(value) <= 80 else '', flags=re.ASCII)
    if not match:
        raise ValueError('更新版本无效')
    return tuple(int(match[i]) for i in (1, 2, 3)) + (('alpha', 'beta', 'preview', 'rc').index(match[4]) if match[4] else 4, int(match[5] or 0))


def asset_name(version, platform='Android'):
    version_key(version)
    return 'Codex-Mobile-Bridge-' + version + '-' + PLATFORM_ASSETS[platform]


def asset_url(version, platform='Android'):
    return REPO + '/releases/download/v' + version + '/' + asset_name(version, platform)


def release_assets(rows):
    if not isinstance(rows, list):
        raise ValueError('GitHub 版本信息无效')
    releases = []
    for row in rows:
        if not isinstance(row, dict) or row.get('draft') is not False:
            continue
        tag = row.get('tag_name', '')
        if not isinstance(tag, str) or not tag.startswith('v'):
            continue
        version = tag[1:]
        try:
            version_key(version)
        except ValueError:
            continue
        expected = {asset_name(version, platform): platform for platform in PLATFORM_ASSETS}
        assets = row.get('assets')
        for asset in assets if isinstance(assets, list) else []:
            if not isinstance(asset, dict) or not isinstance(asset.get('name'), str):
                continue
            platform = expected.get(asset['name'])
            if platform is None or asset.get('browser_download_url') != asset_url(version, platform):
                continue
            size, digest = asset.get('size'), asset.get('digest', '')
            valid_size = type(size) is int and 0 < size <= MAX_SIZE
            valid_digest = isinstance(digest, str) and re.fullmatch(r'sha256:[a-fA-F0-9]{64}', digest)
            notes = row.get('body') or ''
            releases.append({'platform': platform, 'version': version, 'size': size if valid_size else -1,
                             'sha256': digest[7:].lower() if valid_digest else None,
                             'notes': notes[:12000] if isinstance(notes, str) else '',
                             'prerelease': row.get('prerelease') is not False or '-' in version})
    return releases
