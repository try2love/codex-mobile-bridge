"""Build the pinned application-only VNT helper with its source and licenses."""
import filecmp
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
from native_build_paths import build_environment

root = Path(__file__).resolve().parents[1]
crate = root / 'native/bridge-vnt'
env = dict(os.environ, PATH=str(Path.home()/'.cargo/bin') + os.pathsep + os.environ['PATH'])
env = build_environment(env, root)
if sys.platform == 'darwin':
    from macos_compat import minimum_version
    env['MACOSX_DEPLOYMENT_TARGET'] = minimum_version()
subprocess.run(['cargo', 'build', '--release', '--locked', '--manifest-path', str(crate/'Cargo.toml')], env=env, check=True)
destination = root/'dist/vnt'
destination.mkdir(parents=True, exist_ok=True)
name = 'bridge-vnt.exe' if os.name == 'nt' else 'bridge-vnt'
binary = crate/'target/release'/name
packaged = destination/name
if not packaged.is_file() or not filecmp.cmp(binary, packaged, shallow=False):
    shutil.copy2(binary, packaged)
shutil.copy2(crate/'vendor/vnt-core/LICENSE', destination/'VNT-Apache-2.0.txt')
shutil.copy2(crate/'LICENSE', destination/'Bridge-VNT-LICENSE.txt')
with tarfile.open(destination/'bridge-vnt-source.tar.gz', 'w:gz') as archive:
    for path in sorted(crate.rglob('*')):
        if path.is_file() and 'target' not in path.relative_to(crate).parts:
            archive.add(path, arcname='bridge-vnt/'+path.relative_to(crate).as_posix())
print('VNT helper:', packaged)
