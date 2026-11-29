#!/usr/bin/env python3
"""Private stdio interface used by the desktop application."""
import argparse
import json
import os
import sys

DESKTOP_ACTIONS = ['management-stream', 'tailscale-setup', 'read-credentials', 'server-setup', 'connection-credentials', 'snapshot-stream', 'snapshot', 'network-settings', 'save', 'start', 'stop', 'logs', 'test-notification', 'webhook-endpoint', 'deployment', 'export-deployment', 'check-entry', 'devices', 'pairing', 'account', 'accounts', 'cli-access', 'cloud', 'harness', 'desktop-sessions', 'notification-watches', 'transfer-settings', 'network-adaptation', 'serve', 'update-preflight', 'update-prepare', 'update-backup', 'update-apply']
PRIVATE_ACTIONS = ['codex-desktop-launch', 'codex-desktop-runtime', '--terminal-child',
                   'zcode-pipe-host', 'local-service-host', 'antigravity-hook']
if sys.argv[1:2] == ['codex-desktop-launch']:
    parser = argparse.ArgumentParser()
    parser.add_argument('--configuration', required=True)
    parser.add_argument('arguments', nargs=argparse.REMAINDER)
    options = parser.parse_args(sys.argv[2:])
    from bridge.clients.codex.desktop_runtime_windows import ordinary_run
    arguments = options.arguments[1:] if options.arguments[:1] == ['--'] else options.arguments
    raise SystemExit(ordinary_run(options.configuration, arguments))
if sys.platform == 'win32' and os.environ.get('CMB_CODEX_DESKTOP_CONFIGURATION'):
    from bridge.clients.codex.desktop_runtime_windows import run as windows_runtime_main
    raise SystemExit(windows_runtime_main(os.environ['CMB_CODEX_DESKTOP_CONFIGURATION'], sys.argv[1:]))
gateway_arguments = sys.argv[1:]
if '--' in gateway_arguments:
    gateway_arguments = gateway_arguments[:gateway_arguments.index('--')]
gateway_action = (bool(gateway_arguments) and gateway_arguments[0] in DESKTOP_ACTIONS
                  and any(value == '--data-dir' or value.startswith('--data-dir=') for value in gateway_arguments[1:]))
private_action = bool(sys.argv[1:]) and sys.argv[1] in PRIVATE_ACTIONS
if sys.platform == 'win32' and not gateway_action and not private_action:
    from bridge.clients.codex.desktop_runtime_windows import inherited_cli
    inherited_result = inherited_cli(sys.argv[1:])
    if inherited_result is not None:
        raise SystemExit(inherited_result)
if sys.argv[1:2] == ['codex-desktop-runtime']:
    parser = argparse.ArgumentParser()
    parser.add_argument('--configuration', required=True)
    parser.add_argument('arguments', nargs=argparse.REMAINDER)
    options = parser.parse_args(sys.argv[2:])
    from bridge.clients.codex.desktop_runtime_host import run as runtime_main
    arguments = options.arguments[1:] if options.arguments[:1] == ['--'] else options.arguments
    raise SystemExit(runtime_main(options.configuration, arguments))

if len(sys.argv) == 3 and sys.argv[1] == '--terminal-child':
    if sys.platform == 'win32':
        from bridge.platforms.windows.terminal import child_main
    else:
        from bridge.platforms.posix.terminal import child_main
    child_main(sys.argv[2])

if sys.argv[1:2] == ['zcode-pipe-host']:
    if sys.platform == 'darwin' and not getattr(sys, 'frozen', False):
        raise SystemExit('The private ZCode host requires the installed macOS gateway')
    parser = argparse.ArgumentParser()
    parser.add_argument('--data-dir', required=True)
    parser.add_argument('--application', required=True)
    options = parser.parse_args(sys.argv[2:])
    if sys.platform == 'darwin':
        from bridge.clients.zcode.pipe_host import serve
    else:
        from bridge.clients.zcode.local_pipe_host import serve
    serve(options.data_dir, options.application)
    raise SystemExit(0)

if sys.argv[1:2] == ['local-service-host']:
    parser = argparse.ArgumentParser()
    parser.add_argument('--data-dir', required=True)
    parser.add_argument('--name', choices=['zcode-official'], required=True)
    parser.add_argument('--parent-pid', type=int, required=True)
    options = parser.parse_args(sys.argv[2:])
    from bridge.clients.local_rpc_host import serve
    serve(options.data_dir, options.name, options.parent_pid)
    raise SystemExit(0)

if sys.argv[1:2] == ['antigravity-hook']:
    from bridge.clients.antigravity.hook_client import main as hook_main
    raise SystemExit(hook_main(sys.argv[2:]))

from bridge.app.desktop import Desktop


def main():
    sys.stdout.reconfigure(encoding='utf-8')
    sys.stdin.reconfigure(encoding='utf-8')
    parser = argparse.ArgumentParser()
    parser.add_argument('action', choices=DESKTOP_ACTIONS)
    parser.add_argument('--data-dir', required=True)
    parser.add_argument('--plan')
    parser.add_argument('--connection-secrets-stdin', action='store_true')
    parser.add_argument('--defer-legacy-credentials', action='store_true')
    args = parser.parse_args()
    desktop = Desktop(args.data_dir)
    if args.action == 'management-stream':
        # This persistent private channel keeps enrollment and discovery alive
        # while the public gateway is stopped. No network listener is opened.
        try:
            for line in sys.stdin:
                try:
                    value = json.loads(line)
                    action = value.get('action')
                    if action not in ('accounts', 'account', 'cli-access', 'desktop-sessions', 'cloud', 'start', 'stop', 'network-settings', 'save'):
                        raise ValueError('不支持的本机管理操作')
                    method = getattr(desktop, action.replace('-', '_'))
                    result = method() if action == 'stop' else method(value.get('payload') or {})
                    response = {'ok': True, 'result': result}
                except Exception as exc:
                    response = {'ok': False, 'error': str(exc), 'validation': getattr(exc, 'validation', None)}
                print(json.dumps(response, ensure_ascii=False), flush=True)
        finally:
            desktop.close_local()
        return
    if args.action == 'snapshot-stream':
        # Private stdio only; no new network or management endpoint.
        for line in sys.stdin:
            try:
                if json.loads(line) != {'action': 'snapshot'}:
                    raise ValueError('不支持的状态查询')
                result = {'ok': True, 'result': desktop.snapshot()}
            except Exception as exc:
                result = {'ok': False, 'error': str(exc), 'validation': getattr(exc, 'validation', None)}
            print(json.dumps(result, ensure_ascii=False), flush=True)
        return
    if args.action == 'serve':
        import run
        sys.argv = [sys.argv[0], *desktop.argv()]
        run.main(connections=desktop.preferences()['connections'], connection_secrets=json.loads(sys.stdin.read(1000000) or '{}') if args.connection_secrets_stdin else {},
                 defer_legacy_credentials=args.defer_legacy_credentials and sys.platform == 'darwin')
        return
    try:
        if args.action == 'update-preflight':
            from bridge.features.updates.gateway import preflight
            result = preflight(json.loads(sys.stdin.read(100000) or '{}')['target'])
        elif args.action == 'update-prepare':
            from bridge.features.updates.gateway import prepare
            result = prepare(args.data_dir, json.loads(sys.stdin.read(100000) or '{}'))
        elif args.action == 'update-backup':
            from bridge.features.updates.gateway import backup_configuration
            result = backup_configuration(args.data_dir, json.loads(sys.stdin.read(100000) or '{}'))
        elif args.action == 'update-apply':
            from bridge.features.updates.gateway import apply
            result = apply(args.plan)
        elif args.action == 'test-notification':
            result = desktop.test_notification(json.loads(sys.stdin.read(100000) or '{}'))
        elif args.action in ('start', 'network-settings', 'tailscale-setup', 'read-credentials', 'server-setup', 'connection-credentials', 'save', 'webhook-endpoint', 'deployment', 'export-deployment', 'check-entry', 'devices', 'pairing', 'account', 'accounts', 'cli-access', 'harness', 'desktop-sessions', 'notification-watches', 'transfer-settings', 'network-adaptation', 'cloud'):
            result = getattr(desktop, args.action.replace('-', '_'))(json.loads(sys.stdin.read(100000) or '{}'))
        else:
            method = getattr(desktop, args.action.replace('-', '_'))
            result = method()
        print(json.dumps({'ok': True, 'result': result}, ensure_ascii=False))
    except Exception as exc:
        print(json.dumps({'ok': False, 'error': str(exc), 'validation': getattr(exc, 'validation', None)}, ensure_ascii=False))
        sys.exit(1)


if __name__ == '__main__':
    main()
