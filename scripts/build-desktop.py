#!/usr/bin/env python3
"""Build on the target OS; use a project-local venv with requirements-desktop.txt."""
import os
import json
import platform
import subprocess
import sys
from importlib import import_module
from importlib.metadata import distribution
from pathlib import Path
import certifi
root = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(root))
from bridge.features.updates.gateway import DATA_FORMAT
runtime_packages = {'keyring': 'keyring', 'aiohttp': 'aiohttp', 'noise': 'noise.connection'}
for module in runtime_packages.values():
    try:
        import_module(module)
    except ImportError:
        raise SystemExit('Missing desktop runtime dependency: '+module+'. Install requirements-desktop.txt with this Python before building.') from None
if sys.platform == 'darwin':
    from scripts.macos_compat import minimum_version, verify_python
    from PyInstaller.depend.bindepend import get_python_library_path
    verify_python(get_python_library_path())
    os.environ['MACOSX_DEPLOYMENT_TARGET'] = minimum_version()
subprocess.run(['cargo', 'run', '--locked', '--quiet', '-p', 'bridge-tools', '--bin', 'build-client-helpers'], cwd=root, check=True)
subprocess.run(['cargo', 'run', '--locked', '--quiet', '-p', 'bridge-tools', '--bin', 'build-vnt'], cwd=root, check=True)
subprocess.run(['cargo', 'run', '--locked', '--quiet', '-p', 'bridge-tools', '--bin', 'bundle-cloudflared'], cwd=root, check=True)
if sys.platform == 'win32':
    subprocess.run(['cargo', 'run', '--locked', '--quiet', '-p', 'bridge-tools', '--bin', 'bundle-conpty'], cwd=root, check=True)
command = [sys.executable, '-m', 'PyInstaller', '--noconfirm', '--clean', '--onedir', '--name', 'codex-mobile-gateway',
           '--distpath', str(root/'dist'), '--workpath', str(root/'.tmp/pyinstaller'), '--specpath', str(root/'.tmp'),
           '--add-data', str(root/'web')+':web']
command.extend(['--add-data', str(root/'dist/cloudflared')+':cloudflared', '--collect-all', 'paramiko', '--collect-all', 'keyring', '--collect-all', 'aiohttp'])
command.extend(['--add-data', str(root/'dist/vnt')+':vnt'])
command.extend(['--collect-all', 'noise'])
if sys.platform == 'darwin':
    command.extend(['--target-arch', platform.machine()])
if sys.platform == 'win32':
    for relative in ('conpty.dll', 'x86/OpenConsole.exe', 'x64/OpenConsole.exe', 'arm64/OpenConsole.exe'):
        source = root/'dist/conpty'/relative
        command.extend(['--add-binary', str(source)+':'+str(Path('conpty')/Path(relative).parent)])
    for name in ('LICENSE', 'version.json'):
        command.extend(['--add-data', str(root/'dist/conpty'/name)+':conpty'])
# Ship roots and their license explicitly; source users still need only stdlib.
command.extend(['--add-data', certifi.where()+':bridge/features/auth'])
command.extend([
    '--hidden-import', 'bridge.platforms.linux.interfaces',
    '--hidden-import', 'bridge.platforms.macos.interfaces',
    '--hidden-import', 'bridge.platforms.windows.interfaces',
])
certificate_package = distribution('certifi')
license_file = next(p for p in certificate_package.files if p.name == 'LICENSE')
command.extend(['--add-data', str(certificate_package.locate_file(license_file))+':licenses/certifi'])
# The SSH adapter intentionally injects these source modules into remote Python.
for relative in json.loads((root/'scripts/gateway-resources.json').read_text(encoding='utf-8')):
    source_file = root/relative
    command.extend(['--add-data', str(source_file)+':'+str(Path(relative).parent)])
helpers = {'darwin': ('claude-bridge-helper', 'zcode-bridge-helper', 'codex-launcher', 'update-launcher'),
           'win32': ('claude-bridge-helper.exe', 'codex-quit-helper.exe', 'codex-launcher.exe')}
for name in helpers.get(sys.platform, ()):
    command.extend(['--add-binary', str(root/'dist/client-helpers'/name)+':client-helpers'])
command.append(str(root/'desktop.py'))
# Resource paths can exceed Windows' CreateProcess command-line limit. Keep
# PyInstaller isolated, but pass the unchanged argument list over stdin.
subprocess.run([sys.executable, '-c',
                'import json,sys;from PyInstaller.__main__ import run;run(json.load(sys.stdin))'],
               input=json.dumps(command[3:]), text=True, cwd=root, check=True)
source = root/'dist/codex-mobile-gateway'
import shutil
shutil.rmtree(root/'dist/gateway', ignore_errors=True)
source.rename(root/'dist/gateway')
print('Gateway runtime ready:', root/'dist/gateway')

(root/'dist/update-version.json').write_text(json.dumps({'version': json.loads((root/'package.json').read_text(encoding='utf-8'))['version'], 'dataFormat': DATA_FORMAT, 'platform': sys.platform, 'arch': {'aarch64':'arm64', 'arm64':'arm64', 'AMD64':'x64', 'x86_64':'x64'}.get(platform.machine(), platform.machine())}), encoding='utf-8')
