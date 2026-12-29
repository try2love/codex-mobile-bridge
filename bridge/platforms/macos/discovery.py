"""macOS bundle identities, executable metadata and installation paths."""
from functools import lru_cache
import logging
import plistlib
from pathlib import Path
from xml.parsers.expat import ExpatError

from bridge.platforms import stat_fingerprint


@lru_cache(maxsize=256)
def _bundle_metadata(plist, identity):
    """Keep only public metadata. A hit never substitutes for checking the main executable."""
    info = plistlib.loads(plist.read_bytes())
    if not isinstance(info, dict) or stat_fingerprint(plist.stat()) != identity:
        raise ValueError('invalid application metadata')
    name = info.get('CFBundleExecutable')
    if not isinstance(name, str) or Path(name).name != name:
        raise ValueError('invalid executable')
    return info.get('CFBundleIdentifier'), name, str(info.get('CFBundleShortVersionString') or '')


def _bundle_main(application, identifier=None):
    """An alias may select a bundle, but both identity and program must come from it."""
    root = application.resolve(strict=True)

    def member(relative):
        target = (root/relative).resolve(strict=True)
        if not target.is_relative_to(root) or not target.is_file():
            raise ValueError('invalid application bundle member')
        return target

    plist = member('Contents/Info.plist')
    actual, name, version = _bundle_metadata(plist, stat_fingerprint(plist.stat()))
    if identifier is not None and actual != identifier:
        raise ValueError('invalid application identity')
    return member(Path('Contents/MacOS')/name), version


def bundle(path, identifier):
    try:
        executable, version = _bundle_main(path, identifier)
        return {'application': str(path), 'executable': str(executable), 'version': version}
    except ExpatError as exc:
        logging.getLogger(__name__).warning('Skipping invalid application plist %s: %s',
                                            path/'Contents/Info.plist', exc)
    except (OSError, RuntimeError, ValueError, plistlib.InvalidFileException):
        pass
    return None


def candidate(path, identifier):
    application = path if path.suffix == '.app' else next((p for p in path.parents if p.suffix == '.app'), None)
    return bundle(application, identifier) if application else None


def candidates(app_names, roots):
    for root in roots:
        for name in app_names:
            yield root/(name+'.app')
        # Renamed bundles retain their signed application identifier.
        try:
            yield from sorted(root.glob('*.app'))
        except OSError:
            pass


def bundle_executable(application):
    try:
        return _bundle_main(application)[0]
    except (ExpatError, RuntimeError, plistlib.InvalidFileException) as exc:
        raise ValueError('invalid application bundle') from exc


def codex_from_runtime(runtime):
    for parent in runtime.parents:
        if parent.suffix == '.app':
            try:
                return str(bundle_executable(parent))
            except (OSError, ValueError):
                return ''
    return None


def codex_bundles(home):
    for root in (Path('/Applications'), home/'Applications'):
        for name in ('Codex.app', 'ChatGPT.app'):
            application = root/name
            if (application/'Contents/Resources/codex-cli/bin/codex').is_file():
                yield application


def runtime_candidates(executable):
    resources = executable.parent.parent/'Resources'
    for name in ('codex-cli/bin/codex', 'codex'):
        yield resources/name


def claude_home(home, env):
    return home/'Library/Application Support/Claude'
