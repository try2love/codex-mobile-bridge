"""Explicit, local-only binding to the independently installed Harness plugin."""
import hashlib
import json
import os
import stat
import re
import io
import tarfile
import zipfile
from pathlib import Path

from bridge.clients.deepseek.adapter import DeepSeek, BRIDGE_REVISION
from bridge.clients.errors import BridgeUnavailable

SOURCE = Path(__file__).resolve().parent
PACKAGE = 'dsh-codex-mobile-bridge'
# Wire schemas are reviewed independently of plugin release versions.
PROTOCOL = 1
SUPPORTED_REVISIONS = (9, 11, 12)
# Metadata-free bindings must match a reviewed host and manifest of the same revision.
HOST_11 = {
    '9e37a72c384214cf47ca320be771bda6bfc9c37d5bbe98fff8042acc4c995ae2',
    '2cc525a5a2bfe24054b5295fdc39bc0e5e5b87df3323875c9c828438fbf210f0',
}
MANIFEST_11 = {
    'df14310b5c3cfb12bbd57ba1750ca26fbd030589083a8af62a22bec88897d1f7',
    'c0a1297351e558292656063b913744515d9644875e41c9389bf8fa05d40d2f1d',
    '9f5b7c2fd155049f6fedef338f77706845a567819f5bd59c1f85dd4bfd48bcb0',
    '87a2083b855ae0967fbd09216156f13d7f4bbb63b018c64f7166f27f7c0c3d10',
}
DEVELOPMENT_MANIFEST_12 = {
    '8a385514eb7165134387b41cdf78891878c3cab1d06ee7e2ab6b36210328b3ec',
    'ca56bd16f844663d0cf4eae7529e851af173489c2f4d58ebbe73fd0c32dbbd8e',
}


class PluginUpgradeRequired(ValueError):
    pass

def _compatible(plugin):
    return (isinstance(plugin, dict) and plugin.get('name') == PACKAGE
            and isinstance(plugin.get('version'), str)
            and re.fullmatch(r'\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.+-]+)?', plugin['version']) is not None
            and type(plugin.get('protocol')) is int and plugin['protocol'] == PROTOCOL
            and type(plugin.get('revision')) is int and plugin['revision'] in SUPPORTED_REVISIONS)



def package_files():
    return {**{name: (SOURCE/'plugin'/name).read_bytes() for name in
               ('package.json', 'cordis.patch.yml', 'index.mjs', 'README.md')},
            'host.mjs': (SOURCE/'host.mjs').read_bytes(),
            'LICENSE': (SOURCE.parents[2]/'LICENSE').read_bytes(),
            'NOTICE': (SOURCE.parents[2]/'NOTICE').read_bytes(),
            'LICENSE.coding-mobile': (SOURCE.parent/'LICENSE.coding-mobile').read_bytes()}


def export_package(destination):
    if not isinstance(destination, str) or not destination.strip():
        raise ValueError('请选择插件包保存目录')
    target = Path(destination).expanduser().resolve()
    if not target.is_dir():
        raise ValueError('请选择插件包保存目录')
    files = package_files()
    version = json.loads(files['package.json'])['version']
    path = target/f'{PACKAGE}-{version}.zip'
    tar_path = target/f'{PACKAGE}-{version}.tgz'
    if path.exists() or tar_path.exists():
        raise FileExistsError('插件包已存在，请选择其他目录')
    # Never replace a user's existing package or add private connection files.
    with zipfile.ZipFile(path, 'x', compression=zipfile.ZIP_DEFLATED) as archive:
        for name, content in files.items():
            archive.writestr(PACKAGE+'/'+name, content)
    with tar_path.open('xb') as output, tarfile.open(fileobj=output, mode='w:gz') as archive:
        for name, content in files.items():
            entry = tarfile.TarInfo('package/'+name)
            entry.size = len(content); entry.mode = 0o644
            archive.addfile(entry, io.BytesIO(content))
    return {'path': str(path), 'sha256': hashlib.sha256(path.read_bytes()).hexdigest(),
            'tarPath': str(tar_path), 'tarSha256': hashlib.sha256(tar_path.read_bytes()).hexdigest()}


def _private(path):
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or (hasattr(os, 'getuid') and
            (info.st_uid != os.getuid() or info.st_mode & 0o077)):
        raise ValueError('DSH 绑定文件权限不安全')
    if info.st_size > 16384:
        raise ValueError('DSH 绑定文件过大')
    return json.loads(path.read_text('utf-8'))


class ManualDeepSeek(DeepSeek):
    manual = True

    def connection_error(self):
        return '已绑定的 Harness 档案“'+self.binding['profile']+'”尚未连接，请在原客户端重新加载接入插件；无需重复安装桌面接入。'

    def __init__(self, binding_file, instance_id=None):
        path = Path(binding_file).expanduser().absolute()
        if path.name != 'binding.json':
            raise ValueError('请选择插件生成的 binding.json')
        binding = _private(path)
        directory = path.parent.resolve()
        required = ('directory', 'home', 'profileDirectory', 'profile', 'instanceId', 'packageDirectory')
        if binding.get('protocol') != 1 or any(not isinstance(binding.get(key), str) or not binding[key] for key in required):
            raise ValueError('DSH 绑定格式不兼容')
        if instance_id is not None and binding['instanceId'] != instance_id:
            raise ValueError('DSH 插件实例已改变，请重新绑定')
        if binding['directory'] != str(directory) or directory.parent != Path(binding['profileDirectory']).resolve():
            raise ValueError('DSH 绑定目录不匹配')
        if Path(binding['profileDirectory']).resolve() != (Path(binding['home'])/'profiles'/binding['profile']).resolve():
            raise ValueError('DSH 档案目录不匹配')
        self.plugin = binding.get('plugin')
        self._legacy_revision = self._package(binding)
        super().__init__(directory, binding['home'])
        self.binding = binding
        self.receipts_path = directory/'requests.sqlite'
        self._connection()

    def _package(self, binding):
        package = Path(binding['packageDirectory'])
        if binding.get('plugin') is None:
            # A metadata-free bundle can only be tied to this trusted export.
            # Unknown old packages need an explicit plugin-manager upgrade.
            expected = package_files()
            host_revision = manifest_revision = BRIDGE_REVISION
            for name in ('host.mjs', 'index.mjs', 'package.json', 'cordis.patch.yml'):
                content = (package/name).read_bytes()
                if content == expected[name]:
                    continue
                digest = hashlib.sha256(content).hexdigest()
                if name == 'host.mjs' and digest in HOST_11:
                    host_revision = 11
                elif name == 'package.json' and digest in MANIFEST_11:
                    manifest_revision = 11
                elif name != 'package.json' or digest not in DEVELOPMENT_MANIFEST_12:
                    raise PluginUpgradeRequired('DSH 旧通用插件缺少可核验的协议声明，请在原客户端升级插件；原绑定和凭据保留')
            if host_revision != manifest_revision:
                raise PluginUpgradeRequired('DSH 插件清单与运行文件的协议版本不匹配')
            return host_revision
        manifest = json.loads((package/'package.json').read_text('utf-8'))
        declared = {'name': manifest.get('name'), 'version': manifest.get('version'), **manifest.get('dshBridge', {})}
        if not _compatible(binding['plugin']) or declared != binding['plugin']:
            raise ValueError('DSH 插件协议或版本不兼容，请安装受支持的通用插件')

    def _connection(self):
        binding = _private(self.directory/'binding.json')
        config = _private(self.directory/'connection.json')
        identity = lambda value: {key: item for key, item in value.items() if key != 'plugin'}
        if identity(binding) != identity(self.binding) or config.get('instanceId') != self.binding['instanceId'] or config.get('endpoint') != str(self.directory/'endpoint.json'):
            raise ValueError('DSH 插件实例已改变，请重新绑定')
        if self._package(binding) != self._legacy_revision:
            raise PluginUpgradeRequired('DSH 旧通用插件版本已改变，请重新绑定')
        self.plugin = binding.get('plugin')
        token = config.get('token')
        if not isinstance(token, str) or len(token) != 64:
            raise ValueError('DSH 插件凭据无效')
        fingerprint = hashlib.sha256(token.encode()).hexdigest()
        if hasattr(self, 'credential') and self.credential != fingerprint:
            raise ValueError('DSH 插件凭据已改变，请重新绑定')
        self.credential = fingerprint

    def _status(self):
        value = super().call('status')
        if self.plugin is not None:
            if value.get('plugin') != self.plugin or value.get('bridgeRevision') != self.plugin['revision']:
                raise BridgeUnavailable('DSH 插件运行版本与安装版本不匹配，请在原客户端重新加载插件')
        elif value.get('bridgeRevision') != self._legacy_revision:
            raise BridgeUnavailable('DSH 插件版本不兼容，请更新后重新绑定')
        value.update(bindingMode='manual', profile=self.binding['profile'], nativeQuit=False, updateRequired=False)
        return value

    def call(self, action, sid=None, body=None):
        self._connection()
        if action == 'quit':
            raise ValueError('请在第三方客户端中退出应用；网关仅管理接入')
        # Authenticate the running schema before any command, including after hot reload.
        status = self._status()
        return status if action == 'status' else super().call(action, sid, body)

    def discover_existing(self):
        self._connection()
        return {'installed': True, 'updateRequired': False, 'manual': True}

    def ensure_installed(self):
        raise ValueError('当前使用手动安装插件，请在第三方客户端管理插件')

    def uninstall(self):
        raise ValueError('请先解除绑定，再在第三方客户端中卸载插件')


def discover_plugins(home):
    """Inspect explicit Harness profiles, never executable names or arbitrary ports."""
    if not isinstance(home, str) or not home.strip():
        raise ValueError('请选择 Harness 数据目录')
    root = Path(home).expanduser().resolve()
    profiles = root/'profiles'
    if not profiles.is_dir():
        return []
    candidates = []
    for profile in sorted(profiles.iterdir()):
        if profile.is_symlink() or not profile.is_dir():
            continue
        path = profile/'codex-mobile-bridge/binding.json'
        if not path.exists():
            continue
        try:
            adapter = ManualDeepSeek(path)
            if Path(adapter.binding['home']).resolve() != root:
                continue
            candidates.append({'file': str(path), 'profile': adapter.binding['profile']})
        except (OSError, ValueError):
            continue
    return candidates
