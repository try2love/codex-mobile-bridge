"""Run a signed, stand-alone sign-in command with no access to the user's keychain."""
import json
import os
from pathlib import Path
import subprocess


def google_cli(path):
    if not path.is_absolute() or path.is_symlink() or path.name != 'agy' or not path.is_file():
        return False
    if not os.access(path, os.X_OK) or not Path('/usr/bin/sandbox-exec').is_file():
        return False
    requirement = 'anchor apple generic and certificate leaf[subject.OU] = "EQHXZ8M8AV" and identifier "cli"'
    try:
        subprocess.run(['/usr/bin/codesign', '--verify', '--strict', '-R='+requirement, str(path)],
                       timeout=12, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    except (OSError, subprocess.SubprocessError):
        return False
    return True


def isolated_command(executable, directory):
    """Deny the shared vault even if a future CLI ignores the file-only setting."""
    home = Path.home().resolve()
    if (directory.resolve(strict=True) != directory or directory == home or home.is_relative_to(directory)
            or directory.stat().st_uid != os.getuid() or directory.stat().st_mode & 0o077):
        raise ValueError('独立登录目录不可用')
    # Sandbox literals are quoted individually. Neither CLI parameters nor
    # user-entered account names are part of the policy.
    root, folder, image = (json.dumps(str(p), ensure_ascii=False) for p in (home, directory, executable))
    policy = f'''(version 1)
(allow default)
(deny file-write*)
(allow file-write* (subpath {folder}) (literal "/dev/null"))
(deny file-read* (subpath {root}))
(allow file-read* (subpath {folder}) (literal {image}))
(deny mach-lookup (global-name-regex #"^com[.]apple[.](securityd|secd|security[.]|keychain)"))
'''
    return ['/usr/bin/sandbox-exec', '-p', policy, str(executable)]
