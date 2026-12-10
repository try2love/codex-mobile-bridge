"""Read the runtime selected by a verified App-owned Desktop connection."""
from pathlib import Path


def record_stamp(home):
    from .desktop_runtime import directory
    result = []
    for name in ('settings.json', 'active.json', 'takeover.json'):
        try:
            info = (directory(home) / name).stat()
            result.append((info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns))
        except FileNotFoundError:
            result.append(None)
    return tuple(result)


def active_cli(home, *, application=None):
    """Fresh process proof, not merely a saved ready flag or installation path."""
    from .desktop_runtime import VERSION, _read, directory, settings, takeover_disabled, verify_record
    try:
        if takeover_disabled(home):
            return None
        config = settings(home)
        if not isinstance(config, dict):
            return None
        record = _read(directory(home) / 'active.json')
        if (not isinstance(record, dict) or config.get('version') != VERSION or record.get('version') != VERSION
                or record.get('ready') is not True or record.get('home') != config.get('home')
                or record.get('home') != str(Path(home).resolve())
                or record.get('cli') != config.get('cli')
                or not isinstance(record.get('cli'), str) or not Path(record['cli']).is_absolute()
                or record['app']['image'] != config.get('application')
                or application is not None and record['app']['image'] != application):
            return None
        verify_record(record)
        if settings(home) != config or _read(directory(home) / 'active.json') != record:
            return None
        return Path(record['cli'])
    except (OSError, ValueError, KeyError, TypeError):
        return None
