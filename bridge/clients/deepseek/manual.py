"""Explicit, local-only binding to the independently installed Harness plugin."""
import gzip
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
SUPPORTED_REVISIONS = (9, 11, 12, BRIDGE_REVISION)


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
    # Match the independent repository's reproducible package, including timestamps.
    with zipfile.ZipFile(path, 'x') as archive:
        for name, content in sorted(files.items()):
            info = zipfile.ZipInfo(PACKAGE+'/'+name, (1980, 1, 1, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, content)
    with tar_path.open('xb') as output, gzip.GzipFile(filename='', fileobj=output, mode='wb', mtime=0, compresslevel=9) as raw, \
            tarfile.open(fileobj=raw, mode='w') as archive:
        for name, content in sorted(files.items()):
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


def _read_binding(binding_file, instance_id):
    path = Path(binding_file).expanduser().absolute()
    if path.name != 'binding.json':
        raise ValueError('请选择插件生成的 binding.json')
    binding = _private(path)
    directory = path.parent.resolve()
    required = ('directory', 'home', 'profileDirectory', 'profile', 'instanceId', 'packageDirectory')
    if (not isinstance(binding, dict) or type(binding.get('protocol')) is not int or binding['protocol'] != 1
            or any(not isinstance(binding.get(key), str) or not binding[key] for key in required)):
        raise ValueError('DSH 绑定格式不兼容')
    if instance_id is not None and binding['instanceId'] != instance_id:
        raise ValueError('DSH 插件实例已改变，请重新绑定')
    if not Path(binding['packageDirectory']).is_absolute() or binding['directory'] != str(directory) or directory.parent != Path(binding['profileDirectory']).resolve():
        raise ValueError('DSH 绑定目录不匹配')
    if Path(binding['profileDirectory']).resolve() != (Path(binding['home'])/'profiles'/binding['profile']).resolve():
        raise ValueError('DSH 档案目录不匹配')
    return binding, directory


def _declaration(package):
    path = package/'package.json'
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_size > 65536:
        raise ValueError('DSH 插件清单无效')
    manifest = json.loads(path.read_bytes())
    if not isinstance(manifest, dict) or not isinstance(manifest.get('dshBridge', {}), dict):
        raise ValueError('DSH 插件清单无效')
    return {**manifest.get('dshBridge', {}), 'name': manifest.get('name'), 'version': manifest.get('version')}


def plugin_update(saved):
    """Compare local releases even when an older plugin cannot answer status."""
    try:
        available = _declaration(SOURCE/'plugin')['version']
    except (ValueError, OSError):
        return {'state': 'unverified'}
    info = {'available': available, 'state': 'unbound' if not saved else 'unverified'}
    if not saved:
        return info
    try:
        binding, _ = _read_binding(saved['file'], saved['instanceId'])
        installed = _declaration(Path(binding['packageDirectory']))
        version = installed.get('version')
        if (installed['name'] != PACKAGE or not isinstance(version, str) or len(version) > 80
                or not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.+-]+)?', version)):
            return info
        info['installed'] = version
        if not _compatible(installed):
            info['state'] = 'incompatible'
        elif binding.get('plugin') != installed:
            info['state'] = 'reload'
        else:
            from bridge.features.updates.release_catalog import version_key
            info['state'] = 'compatible'
            if version_key(version.split('+')[0]) < version_key(available):
                info['state'] = 'update'
    except (OSError, ValueError, TypeError, KeyError, RuntimeError):
        pass  # A missing or replaced binding must not hide the offline export.
    return info


class ManualDeepSeek(DeepSeek):
    manual = True

    def connection_error(self):
        return '已绑定的 Harness 档案“'+self.binding['profile']+'”尚未连接，请在原客户端重新加载接入插件；无需重复安装桌面接入。'

    def __init__(self, binding_file, instance_id=None):
        binding, directory = _read_binding(binding_file, instance_id)
        super().__init__(directory, binding['home'])
        self.binding = binding
        self.receipts_path = directory/'requests.sqlite'
        self._connection()

    @property
    def plugin(self):
        return self.binding.get('plugin')

    def _package(self, binding):
        if not isinstance(binding.get('packageDirectory'), str) or not Path(binding['packageDirectory']).is_absolute():
            raise ValueError('DSH 插件目录不匹配')
        package = Path(binding['packageDirectory'])
        plugin = binding.get('plugin')
        if plugin is not None:
            declared = _declaration(package)
            if not _compatible(plugin) or not _compatible(declared):
                raise PluginUpgradeRequired('DSH 插件协议不兼容，请检查网关与插件版本；原绑定和凭据保留')
            if declared != plugin:
                raise PluginUpgradeRequired('已安装的插件尚未生效，请等任务结束后在原客户端重新加载插件')
            if binding['packageDirectory'] == self.binding['packageDirectory']:
                return
        # A manager may install the same release under a new versioned path.
        # Trust a move automatically only for the exact bundled runtime.
        expected = package_files()
        for name in ('host.mjs', 'index.mjs', 'package.json', 'cordis.patch.yml'):
            path = package/name
            info = path.lstat()
            if (not stat.S_ISREG(info.st_mode) or info.st_size != len(expected[name])
                    or path.read_bytes() != expected[name]):
                if plugin is not None:
                    raise ValueError('DSH 插件目录已变化，无法核对来源，请重新绑定')
                raise PluginUpgradeRequired('DSH 旧通用插件缺少可核验的协议声明，请在原客户端升级插件；原绑定和凭据保留')

    def _connection(self):
        binding = _private(self.directory/'binding.json')
        config = _private(self.directory/'connection.json')
        def identity(value):
            return {key: item for key, item in value.items() if key not in ('plugin', 'packageDirectory')}
        if (not isinstance(binding, dict) or not isinstance(config, dict)
                or identity(binding) != identity(self.binding) or config.get('instanceId') != self.binding['instanceId']
                or config.get('endpoint') != str(self.directory/'endpoint.json')):
            raise ValueError('DSH 插件实例已改变，请重新绑定')
        token = config.get('token')
        if not isinstance(token, str) or len(token) != 64:
            raise ValueError('DSH 插件凭据无效')
        fingerprint = hashlib.sha256(token.encode()).hexdigest()
        if hasattr(self, 'credential') and self.credential != fingerprint:
            raise ValueError('DSH 插件凭据已改变，请重新绑定')
        self._package(binding)
        self.credential = fingerprint
        return binding, config

    def call(self, action, sid=None, body=None):
        if action == 'quit':
            raise ValueError('请在第三方客户端中退出应用；网关仅管理接入')
        binding, config = self._connection()
        try:
            endpoint = _private(self.directory/'endpoint.json')
        except OSError as exc:
            raise BridgeUnavailable(self.connection_error()) from exc
        if not isinstance(endpoint, dict):
            raise BridgeUnavailable(self.connection_error())
        connection = (config, endpoint)
        plugin = binding.get('plugin')
        revision = plugin['revision'] if plugin else None
        request = {}
        if (revision in (9, 11) and type(plugin.get('preferredRevision')) is int
                and plugin['preferredRevision'] == BRIDGE_REVISION):
            revision = BRIDGE_REVISION
            request = {'revision': revision, 'identityOnly': action != 'status'}
        # One authenticated generation for both calls. Never retry or downgrade a write.
        value = super().call('status', body=request, expected_connection=connection)
        if (value.get('connected') is not True or type(value.get('bridgeRevision')) is not int
                or plugin is not None and (not _compatible(value.get('plugin')) or
                                           value['plugin'] != plugin or value['bridgeRevision'] != revision)
                or plugin is None and value['bridgeRevision'] not in (11, 12, BRIDGE_REVISION)):
            raise BridgeUnavailable('DSH 插件运行版本与安装版本不匹配，请在原客户端重新加载插件')
        self.binding = binding
        if action == 'status':
            value.update(bindingMode='manual', profile=binding['profile'], nativeQuit=False, updateRequired=False)
            return value
        return super().call(action, sid, body, expected_connection=connection)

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
