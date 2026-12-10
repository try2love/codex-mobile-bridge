"""Stable compiler source paths for desktop and mobile native artifacts."""
import os
from pathlib import Path


def append_rust_flags(env, flags):
    # Cargo splits RUSTFLAGS on whitespace. The encoded form also supports
    # checkouts/toolchains with spaces and takes precedence over RUSTFLAGS.
    encoded = env.get('CARGO_ENCODED_RUSTFLAGS')
    existing = (encoded.split('\x1f') if encoded else []) if encoded is not None else env.get('RUSTFLAGS', '').split()
    env['CARGO_ENCODED_RUSTFLAGS'] = '\x1f'.join([*existing, *flags])
    env.pop('RUSTFLAGS', None)


def build_environment(env, root):
    env = dict(env)
    home = Path.home()
    paths = [(home, 'home'),
             (env.get('CARGO_HOME', home / '.cargo'), 'cargo'),
             (env.get('RUSTUP_HOME', home / '.rustup'), 'rustup')]
    for key in ('RUNNER_TEMP', 'CARGO_TARGET_DIR', 'CMB_CLOUD_RUST_SYSROOT',
                'ANDROID_NDK_HOME', 'CMB_CLOUD_OHOS_NATIVE'):
        if env.get(key):
            paths.append((env[key], key.lower()))
    paths.append((root, 'source'))
    flags = []
    for value, label in paths:
        path = str(Path(value).resolve())
        # rustc applies mappings textually; Windows crates may emit either separator.
        for prefix in dict.fromkeys((path, path.replace(os.sep, '/'))):
            flags.append('--remap-path-prefix=' + prefix + '=/bridge/' + label)
    append_rust_flags(env, flags)
    return env
