"""Lexical host paths for native records. No filesystem access or file grants."""
import os
from pathlib import PurePosixPath, PureWindowsPath
import re
from urllib.parse import unquote, urlsplit

HOST_PATH = PureWindowsPath if os.name == 'nt' else PurePosixPath
MARKDOWN_PATH = re.compile(r'!?\[[^\]\n]*\]\((?:<([^>]+)>|([^\n)]+))\)')


def markdown_paths(text):
    for match in MARKDOWN_PATH.finditer(text):
        yield match[1] or match[2]


def file_uri_path(uri, *, windows=None, allow_unc=False):
    """Decode a file URI once, under the target host's rules. Keep UNC opt-in."""
    if not isinstance(uri, str) or uri[:5].lower() != 'file:' or re.search(r'[\x00-\x1f?#]', uri):
        return None
    try:
        parsed = urlsplit(uri)
        value = unquote(parsed.path, errors='strict')
    except ValueError:
        return None
    if not value or re.search(r'[\x00-\x1f]', value):
        return None
    authority = parsed.netloc if parsed.netloc.lower() != 'localhost' else ''
    if windows is None:
        windows = HOST_PATH is PureWindowsPath
    if windows:
        if re.search(r'%(?:2f|5c)', parsed.path, re.IGNORECASE):
            return None
        if authority:
            if (not allow_unc or re.search(r'[:@\\%\s]', authority) or authority in ('.', '..')
                    or value.split('/')[1] in ('', '.', '..')):
                return None
            value = '//' + authority + value
        elif re.match(r'^/[A-Za-z]:[\\/]', value):
            value = value[1:]
        path = PureWindowsPath(value)
        if authority:
            if not path.drive.startswith('\\\\') or ':' in value or '\\' in value:
                return None
        elif not re.fullmatch(r'[A-Za-z]:', path.drive) or ':' in value[2:]:
            return None
    else:
        if authority:
            return None
        path = PurePosixPath(value)
    if not path.is_absolute() or '..' in path.parts:
        return None
    return path


def native_path(value):
    """Only a URI carries escapes. An OS path may literally contain '%20'."""
    if isinstance(value, str) and value[:5].lower() == 'file:':
        return file_uri_path(value, allow_unc=True)
    return HOST_PATH(value)
