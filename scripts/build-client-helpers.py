#!/usr/bin/env python3
"""Build and self-check native client lifecycle helpers without controlling apps."""
import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path


def build():
    root = Path(__file__).resolve().parents[1]
    source = root/'bridge/platforms'
    target = root/'dist/client-helpers'
    target.mkdir(parents=True, exist_ok=True)
    if sys.platform == 'darwin':
        sys.path.insert(0, str(root))
        from scripts.macos_compat import minimum_version, verify_binary
        deployment_target = platform.machine()+'-apple-macosx'+minimum_version()
        compiler = shutil.which('swiftc')
        if not compiler:
            raise RuntimeError('Swift compiler required for macOS client helpers')
        cache = root/'.tmp/claude-helper/module-cache'
        cache.mkdir(parents=True, exist_ok=True)
        for native_source, output_name in [(source/'macos/claude-helper.swift', 'claude-bridge-helper'),
                                           (source/'macos/zcode-helper.swift', 'zcode-bridge-helper'),
                                           (source/'macos/codex-launcher.swift', 'codex-launcher'),
                                           (source/'macos/update-launcher.swift', 'update-launcher')]:
            helper = str(target/output_name)
            subprocess.run([compiler, '-O', '-target', deployment_target, '-module-cache-path', str(cache), str(native_source), '-o', helper], check=True)
            subprocess.run(['/usr/bin/strip', '-S', '-x', helper], check=True)
            subprocess.run(['/usr/bin/codesign', '--force', '--sign', '-', helper], check=True)
            verify_binary(Path(helper))
            subprocess.run([helper, '--self-check'], check=True, timeout=10)
    elif sys.platform == 'win32':
        framework = Path(os.environ.get('WINDIR', 'C:/Windows'))/'Microsoft.NET/Framework64/v4.0.30319'
        identity = source/'windows/executable-identity.cs'
        for output_name, *sources in [
                ('claude-bridge-helper.exe', source/'windows/claude-helper.cs', identity),
                ('codex-quit-helper.exe', source/'windows/codex-quit-helper.cs', identity),
                ('codex-launcher.exe', source/'windows/codex-launcher.cs')]:
            subprocess.run([str(framework/'csc.exe'), '/nologo', '/target:exe', '/platform:x64', '/optimize+', '/debug-',
                            '/out:'+str(target/output_name),
                            *['/reference:'+str(framework/'WPF'/name) for name in
                              ['UIAutomationClient.dll', 'UIAutomationTypes.dll', 'WindowsBase.dll']],
                            '/reference:System.Web.Extensions.dll',
                            *map(str, sources)], check=True)
            subprocess.run([str(target/output_name), '--self-check'], check=True)
    return target


if __name__ == '__main__':
    build()
