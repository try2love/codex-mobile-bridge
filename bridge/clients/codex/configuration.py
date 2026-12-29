"""Codex configuration and handshake checks shared by local and SSH readers."""
import re


def daemon_version(info):
    """The shared server reports its own build under the first client's name."""
    agent = info.get('userAgent') if isinstance(info, dict) else None
    if not isinstance(agent, str):
        return None
    match = re.match(r'^[A-Za-z0-9_.-][A-Za-z0-9_. -]*/([A-Za-z0-9_.+-]+)(?:\s|$)', agent)
    return match.group(1) if match else None


def current_app_server(info):
    """Use the same schema as the Rust control and stdio clients."""
    version = daemon_version(info)
    if not version or len(version) > 128 or not info['userAgent'].isprintable():
        return False
    if version == '0.180.0-alpha.5.1':  # Windows Desktop ships the exact 0.180.0 schema.
        return True
    match = re.fullmatch(r'(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)'
                         r'(?:\+[a-zA-Z0-9-]+(?:\.[a-zA-Z0-9-]+)*)?', version)
    if not match:
        return False
    parts = tuple(map(int, match.groups()))
    return max(parts) < 2**64 and parts >= (0, 180, 0)


def magpie_managed(config):
    profile = (config.get('profiles') or {}).get(config.get('profile')) or {}
    effective = {**config, **profile}
    provider = effective.get('model_provider') or 'openai'
    if (provider == 'magpie' or
            str(effective.get('model_catalog_json', '')).replace('\\', '/').rsplit('/', 1)[-1] == 'magpie-models.json'):
        return True
    definition = (effective.get('model_providers') or {}).get(provider) or {}
    endpoint = definition.get('base_url') or (effective.get('openai_base_url') if provider == 'openai' else None)
    return bool(re.fullmatch(r'(?i)https?://(?:localhost|127\.0\.0\.1|\[::1\]):3425(?:/v1)?/?',
                             str(endpoint or '').strip()))
