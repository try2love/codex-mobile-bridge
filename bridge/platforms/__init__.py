"""Native OS operations; application policies remain in their feature modules."""


class QuitNotDispatched(ValueError):
    """The native helper proved it exited before sending the quit command."""


def stat_fingerprint(info):
    """Installation cache key shared by file readers and persisted discovery results."""
    return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns


def discovery_file(path):
    """Probe a single installation candidate without failing on protected directories."""
    try:
        return path.is_file()
    except OSError:
        return False


def desktop(platform):
    if platform == 'win32':
        from .windows import desktop as native
    elif platform == 'linux':
        from .linux import desktop as native
    else:
        from .macos import desktop as native
    return native


def discovery(platform):
    if platform == 'darwin':
        from .macos import discovery as native
    elif platform == 'win32':
        from .windows import discovery as native
    else:
        from .linux import discovery as native
    return native
