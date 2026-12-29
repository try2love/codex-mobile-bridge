#!/usr/bin/env python3
"""Run the desktop bridge. Remote access requires the packaged crypto dependency."""
import argparse
import ipaddress
import getpass
import json
import logging
import os
import secrets
import shutil
import signal
import sys
import threading
from pathlib import Path
from urllib.parse import urlsplit

from bridge.features.auth.auth import password_record
from bridge.api.httpd import GatewayServer
from bridge.app.cloud import create_cloud_server
from bridge.app.lifecycle import GatewayControl, request_pairing
from bridge.features.auth.pairing import phone_origin
from bridge.app.service import Bridge
from bridge.app.network_runtime import NetworkRuntime
from bridge.features.network.ssh_tunnel import SSHTunnel
from bridge.features.notifications.addresses import AddressNotifications, ready_url, gateway_ready, entry_urls
from bridge.features.notifications.channels import Notifications
import bridge.features.network.addresses as network
import bridge.features.network.interfaces as interfaces
from bridge.features.network.runtime import DynamicListenerManager, RuntimeNetworkMonitor
from bridge.features.network.adaptation import NetworkAdaptation, settings as adaptation_settings, migrate_legacy_interfaces

ROOT = Path(__file__).resolve().parent


def save_config(path, config):
    temp = path.with_suffix(".tmp")
    temp.write_text(json.dumps(config, ensure_ascii=False, indent=2) + "\n", encoding='utf-8')
    temp.chmod(0o600)
    temp.replace(path)


def phone_control(directory, address):
    """Source-only users have no desktop pairing panel. Never log a grant."""
    if not sys.stdin.isatty() or not sys.stdout.isatty():
        raise ValueError('请在电脑的交互式终端中操作，勿重定向配对信息')
    if address is not None:
        origin = phone_origin(address)
        url = urlsplit(origin)
        if url.scheme != 'https' or not ipaddress.ip_address(url.hostname).is_private:
            raise ValueError('请使用当前网关显示的局域网 HTTPS 地址')
        grant = request_pairing(directory, {'action': 'create', 'url': origin})
        print('请将下面的链接直接粘贴到 Bridge App 中。链接仅限一次，五分钟内有效，请勿分享。')
        print(grant['url'])
        return

    def devices(**value):
        return request_pairing(directory, {'action': 'devices', 'value': value})

    pending = [row for row in devices()['sessions'] if row.get('confirmationPending')]
    if not pending:
        raise ValueError('请先在原手机上打开这台电脑，等待出现确认码')
    index = 1
    if len(pending) > 1:
        for number, row in enumerate(pending, 1):
            print(f"{number}. {ipaddress.ip_address(row['ip'])}")
        index = int(input('选择原手机的编号：'))
        if not 1 <= index <= len(pending):
            raise ValueError('设备编号无效')
    code = getpass.getpass('请输入手中原手机上显示的六位确认码：').strip()
    devices(action='approve-device', id=pending[index - 1]['id'], code=code)
    print('已确认原手机。')


def main(connections=None, connection_secrets=None, *, defer_legacy_credentials=False):
    connection_secrets = connection_secrets or {}
    # Redirected Windows streams may use a codec that cannot encode Chinese.
    sys.stdout.reconfigure(encoding='utf-8')
    sys.stderr.reconfigure(encoding='utf-8', errors='backslashreplace')
    parser = argparse.ArgumentParser(description="Codex App 手机网关")
    parser.add_argument("--config", type=Path, default=ROOT / ".local/config.json")
    parser.add_argument("--lan", action="store_true", help="监听局域网；默认只监听本机")
    parser.add_argument('--listen-ipv6', action='append', default=[], metavar='ADDRESS',
                        help='额外监听指定 IPv6 地址，例如 ::1 或 ::；仅 IPv6，公网入口仍须 --origin')
    parser.add_argument("--tunnel", action="store_true", help="同时启动 Cloudflare 临时 HTTPS 外网入口")
    parser.add_argument("--ssh-target", help="自有服务器的已有 SSH Host 别名或 user@hostname")
    parser.add_argument("--ssh-remote-port", type=int, default=18787, help="SSH 服务器回环监听端口")
    tunnel_name = 'cloudflared.exe' if os.name == 'nt' else 'cloudflared'
    tunnel_bin = ROOT / '.local/bin' / tunnel_name
    parser.add_argument("--cloudflared", type=Path, default=tunnel_bin if tunnel_bin.is_file() else Path(shutil.which(tunnel_name) or str(tunnel_bin)), help="Cloudflare 客户端路径")
    parser.add_argument("--ipc-path", help="桌面 IPC 地址；Windows 为本机命名管道路径")
    parser.add_argument("--codex-bin", type=Path, help="桌面 App 的 Codex 可执行文件路径")
    parser.add_argument("--port", type=int, default=8787)
    parser.add_argument("--origin", action="append", default=[], help="允许的 HTTPS 穿透源，例如 https://codex.example.com")
    control = parser.add_mutually_exclusive_group()
    control.add_argument("--set-password", action="store_true", help="交互式设置登录密码，不启动服务")
    control.add_argument("--pair-lan", metavar="HTTPS_URL", help="为运行中的网关生成一次性局域网配对链接")
    control.add_argument("--confirm-phone", action="store_true", help="在本机确认升级前已绑定的手机")
    parser.add_argument("--no-auth", action="store_true", help="本次运行明确关闭账号密码验证")
    parser.add_argument("--codex-home", type=Path, default=Path(os.environ.get("CODEX_HOME", str(Path.home() / ".codex"))))
    args = parser.parse_args()
    if args.pair_lan is not None or args.confirm_phone:
        try:
            phone_control(args.config.parent, args.pair_lan)
        except (ValueError, OSError, EOFError) as exc:
            parser.error(str(exc))
        return
    if not 1 <= args.port <= 65535:
        parser.error("端口必须为 1–65535")
    try:
        ipv6_addresses = list(dict.fromkeys(str(ipaddress.IPv6Address(value)) for value in args.listen_ipv6))
        if any('%' in value for value in ipv6_addresses):
            raise ValueError('不支持带区域标识的 IPv6 地址')
    except ValueError as exc:
        parser.error(str(exc))
    if args.ssh_target:
        from bridge.features.network.access import validate
        validate({'sshTarget': args.ssh_target, 'sshRemotePort': args.ssh_remote_port})
    os.umask(0o077)
    args.config.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    first_login = args.config.parent / "首次登录.txt"
    if args.config.exists():
        config = json.loads(args.config.read_text(encoding='utf-8'))
    else:
        password = secrets.token_urlsafe(18)
        config = {"auth": {"mode": "password", "username": "admin", **password_record(password)}, "origins": []}
        save_config(args.config, config)
        first_login.write_text("Codex App 手机网关\n账号：admin\n密码：" + password + "\n\n仅用于此网关，与 Codex 模型登录无关。\n修改密码：python run.py --set-password\n", encoding='utf-8')
        first_login.chmod(0o600)
    if args.set_password:
        password = getpass.getpass("新密码（至少 12 位）：")
        if len(password) < 12 or password != getpass.getpass("再次输入："):
            parser.error("密码太短或两次输入不一致")
        config["auth"].update(mode="password", **password_record(password))
        save_config(args.config, config)
        first_login.unlink(missing_ok=True)
        print("密码已更新。请重新启动网关。")
        return
    rows = interfaces.enumerate_interfaces()
    config = migrate_legacy_interfaces(args.config, rows)
    if config["auth"].get("mode") not in ("password", "none"):
        parser.error("auth.mode 只能为 password 或 none")
    if args.no_auth:
        config["auth"]["mode"] = "none"
    if config['auth']['mode'] == 'none' and any(not ipaddress.IPv6Address(value).is_loopback for value in ipv6_addresses):
        parser.error('非回环 IPv6 监听需要启用网关登录验证')
    from bridge.features.network.access import origin as normalize_origin, validate_connections, public_urls, public_url
    legacy_addresses = config.get('lanAddresses')
    raw_interfaces = config.get('lanInterfaces',
                                interfaces.migrate_addresses_to_interfaces(rows, legacy_addresses))
    preferences = {'connections': config.get('connections', []) if connections is None else connections,
                   'lan': args.lan, 'port': args.port,
                   'localAccess': config.get('localAccess', True), 'cloudflared': str(args.cloudflared),
                   'lanAddresses': network.selected_addresses(legacy_addresses),
                   'lanInterfaces': interfaces.selected_interfaces(raw_interfaces)}
    entries = validate_connections(preferences)
    preferences['connections'] = entries
    if config['auth']['mode'] == 'none' and any(c['enabled'] and c['accessMode'] == 'tailscale' and c['tailscaleMode'] == 'funnel' for c in entries):
        parser.error('Funnel 公网入口需要启用网关登录验证；手机仍可扫码配对。')
    args.tunnel = args.tunnel or any(c['enabled'] and c['accessMode'] == 'quick' for c in entries)
    if entries:
        config['publicUrl'] = public_url(preferences)
    origins = config.get("origins", []) + args.origin + public_urls(preferences)
    for index, value in enumerate(origins):
        parsed = urlsplit(value)
        if parsed.scheme != "https" or not parsed.hostname or parsed.path or parsed.query or parsed.fragment or parsed.username or parsed.password:
            parser.error("额外 origin 必须是完整 HTTPS 源且不能有路径")
        try:
            origins[index] = normalize_origin(value)
        except ValueError as exc:
            parser.error(str(exc))
    if args.lan:
        hosts = ['127.0.0.1', 'localhost'] + network.bindings(preferences, rows)[1:]
    else:
        hosts = ['127.0.0.1', 'localhost']
    # The dynamic listener owner publishes each LAN URL only once TLS is ready.
    config["origins"] = sorted(set(origins + [f"http://{host}:{args.port}" for host in ('127.0.0.1', 'localhost')]))
    config["origins"].extend(f'https://[{ip}]:{args.port}' for ip in ipv6_addresses if ip != '::1')
    if '::1' in ipv6_addresses:
        config['origins'].append(f'http://[::1]:{args.port}')
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")
    bridge = Bridge(args.codex_home, args.config.parent, ipc_path=args.ipc_path, codex_bin=args.codex_bin,
                    desktop_account_events=True)
    servers = []
    tailscale_port = None
    try:
        # Auto-LAN and selected adapters are owned by the runtime monitor, so
        # DHCP changes replace listeners without a gateway restart.
        startup_bindings = ['127.0.0.1'] if args.lan else network.bindings(preferences, rows)
        startup_bindings += ipv6_addresses
        for address in startup_bindings:
            servers.append(GatewayServer((address, args.port), bridge, config, ROOT / 'web', args.config.parent,
                                         **({'shared': servers[0]} if servers else {})))
        if any(c['enabled'] and c['accessMode'] == 'tailscale' for c in entries):
            # A pre-existing loopback SSH forward can shadow a LAN
            # listener on args.port. Give Tailscale an unambiguous local owner.
            private = GatewayServer(('127.0.0.1', 0), bridge, config, ROOT / 'web', args.config.parent, shared=servers[0])
            servers.append(private)
            tailscale_port = private.server_address[1]
    except OSError:
        if servers:
            servers[0].harness.close()
            servers[0].desktop_sessions.close()
        for listener in servers:
            listener.server_close()
        bridge.close()
        raise
    server = servers[0]
    listener_manager = DynamicListenerManager(
        server, args.port, bridge, config, ROOT / 'web', GatewayServer,
    )
    listener_threads = []
    pid_file = args.config.parent / "gateway.pid"
    pid_file.write_text(str(os.getpid()), encoding='utf-8')
    control = GatewayControl(args.config.parent)
    ssh_tunnels = []
    monitor = RuntimeNetworkMonitor(args.config.parent, preferences, args.port, listener_manager,
                                    server.instance_id, pid=os.getpid(),
                                    enabled=adaptation_settings(args.config.parent)['enabled'])
    adaptation = NetworkAdaptation(args.config.parent, monitor)
    for listener in servers:
        listener.network_adaptation = adaptation
    def notification_urls():
        if not gateway_ready(args.port, server.instance_id):
            return []
        from bridge.features.notifications.channels import read_json
        external = {}
        for entry in network_runtime.preferences['connections']:
            status = read_json(args.config.parent/('ssh-status-'+entry['id']+'.json'), {})
            if status.get('pid') == os.getpid():
                external[entry['id']] = status
        tunnel = network_runtime.quick
        if tunnel and not tunnel.entry_stable():
            return []
        return entry_urls(network_runtime.preferences, hosts, ready_url(tunnel, args.port, server.instance_id), external,
                          lan_addresses=monitor.addresses())
    address_notifications = AddressNotifications(args.config.parent, notification_urls, server.instance_id)
    notifications = Notifications(bridge, args.config.parent, lambda: server.origins, lambda: config.get('publicUrl', ''), desktop_sessions=server.desktop_sessions)
    from bridge.features.network.cloud_profiles import CloudConnectors
    cloud = CloudConnectors(args.config.parent, server)
    def valid_push_session(key):
        with server.auth.lock:
            session = server.auth.sessions.get(key)
            return bool(session and server.auth.valid(session) and server.auth.permitted(session["ip"]))
    notifications.mobile_push.session_valid = valid_push_session
    bridge.accounts.monitor.mobile_quota = notifications.quota_notice
    for listener in servers:
        listener.notifications = notifications
    def stop_signal(signum, frame):
        raise KeyboardInterrupt()
    signal.signal(signal.SIGTERM, stop_signal)
    from bridge.features.network.discovery import ConnectionDiscovery
    from bridge.features.network.access import phone_urls
    def create_connection(entry, prefs, secret):
        nonlocal tailscale_port
        mode = entry['accessMode']
        if mode == 'server':
            from bridge.features.network.server_connection import managed, ManagedForward, startup_credentials
            if not managed(entry, args.config.parent):
                return SSHTunnel(entry['sshTarget'], entry['sshRemotePort'], args.port, args.config.parent, entry['id'])
            secret = startup_credentials(entry, args.config.parent, secret, defer_legacy=defer_legacy_credentials)
            return ManagedForward(entry, args.port, args.config.parent, secret) if secret is not None else None
        if mode == 'cloudflare':
            from bridge.features.network.named_tunnel import NamedTunnel
            from bridge.features.network.server_connection import startup_credentials
            secret = startup_credentials(entry, args.config.parent, secret, defer_legacy=defer_legacy_credentials)
            return NamedTunnel(prefs['cloudflared'], entry, args.config.parent, secret.get('tunnelToken', '')) if secret is not None else None
        if mode == 'tailscale':
            from bridge.features.network.tailscale import TailscaleTunnel
            if tailscale_port is None:
                private = GatewayServer(('127.0.0.1', 0), bridge, config, ROOT / 'web', args.config.parent, shared=server)
                private.connection_discovery = discovery
                thread = threading.Thread(target=private.serve_forever, kwargs={'poll_interval': 0.5}, daemon=True)
                thread.start()
                listener_threads.append((private, thread))
                servers.append(private)
                tailscale_port = private.server_port
            def target_is_current(value):
                parsed = urlsplit(value)
                try:
                    port = parsed.port
                except ValueError:
                    return False
                return (parsed.scheme == 'http' and parsed.hostname == '127.0.0.1'
                        and parsed.path in ('', '/') and not parsed.query
                        and not parsed.fragment and port is not None
                        and gateway_ready(port, server.instance_id))
            return TailscaleTunnel(entry, tailscale_port, args.config.parent, target_validator=target_is_current)
        return None
    # Explicit CLI-only transports retain their existing lifetime. Desktop edits
    # reconcile only saved entries and never silently remove an unmanaged flag.
    if args.tunnel and not any(entry['enabled'] and entry['accessMode'] == 'quick' for entry in entries):
        entries.extend(validate_connections({'connections': [{'id': 'cli-quick', 'name': 'CLI', 'enabled': True, 'accessMode': 'quick'}]}))
    network_runtime = NetworkRuntime(server, config, args.config.parent, preferences, origins, monitor, create_connection)
    monitor.network_changed = network_runtime.network_changed
    monitor.network_cancelled = network_runtime.cancel_network_check
    discovery = ConnectionDiscovery(args.config.parent, server, lambda: phone_urls(
        network_runtime.preferences, monitor.addresses(),
        network_runtime.quick.url if network_runtime.quick and network_runtime.quick.entry_stable() else ''))
    listener_manager.configure = lambda listener: setattr(listener, 'connection_discovery', discovery)
    try:
        monitor.scan(initial=True)
    except Exception:
        monitor.close()
        raise
    print("Codex App 手机网关已启动", flush=True)
    for origin in sorted(server.origins):
        if not config.get("localAccess", True) and urlsplit(origin).hostname in ("127.0.0.1", "localhost"):
            continue
        print("  " + origin, flush=True)
    print("登录方式：" + ("本机免密，手机需配对" if config["auth"]["mode"] == "none" else "账号密码或手机配对"), flush=True)
    if args.lan and sys.stdout.isatty():
        print("首次使用局域网时，请在另一个终端运行 run.py --pair-lan 及上方的局域网 HTTPS 地址。", flush=True)
    if first_login.exists():
        print("首次登录凭据：" + str(first_login), flush=True)
    try:
        if args.ssh_target:
            ssh_tunnel = SSHTunnel(args.ssh_target, args.ssh_remote_port, args.port, args.config.parent, 'cli')
            ssh_tunnels.append(ssh_tunnel)
            ssh_tunnel.start()
        network_runtime.start(connection_secrets)
        for listener in servers:
            listener.connection_discovery = discovery
        notifications.start()
        try:
            cloud.start(lambda: create_cloud_server(server))
        except ImportError:
            cloud.status('unavailable', 'cloud_dependencies_missing')
        address_notifications.start()
        monitor.start()
        bridge.accounts.monitor.start()
        control.start(server.shutdown, server.pairing.control, server.instance_id, server.auth, bridge.account.control, server.notifications.control, bridge.accounts_control, server.harness.control, server.desktop_sessions.control, bridge.cli_access_control, network_adaptation=adaptation.control, cloud=cloud.control,
                      restart_impact=lambda: bridge.restart_impact(server.harness), network_settings=network_runtime.control)
        for listener in servers[1:]:
            thread = threading.Thread(target=listener.serve_forever, kwargs={'poll_interval': 0.5}, daemon=True)
            thread.start()
            listener_threads.append((listener, thread))
        server.desktop_sessions.start()
        server.serve_forever(poll_interval=0.5)
    except KeyboardInterrupt:
        pass
    finally:
        cloud.close()
        monitor.close()
        network_runtime.close()
        for listener, thread in listener_threads:
            listener.shutdown()
            thread.join()
        server.harness.close()
        server.desktop_sessions.close()
        address_notifications.close()
        bridge.accounts.monitor.close()
        notifications.close()
        for ssh_tunnel in ssh_tunnels:
            ssh_tunnel.close()
        bridge.close()
        for listener in servers:
            listener.server_close()
        if pid_file.exists() and pid_file.read_text(encoding='utf-8').strip() == str(os.getpid()):
            pid_file.unlink()
        control.close()


if __name__ == "__main__":
    main()
