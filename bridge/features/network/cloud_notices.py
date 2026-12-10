import asyncio
import json
import uuid

from bridge.features.network.cloud_account import CloudError
from bridge.features.network.cloud_crypto import MAX_NOTICE, decode_key, open_notice, seal_notice


async def reply(owner, socket, signal):
    binding, request = signal.get('binding_id'), signal.get('request_id')
    operation = signal.get('operation')
    try:
        if (str(uuid.UUID(binding)) != binding or str(uuid.UUID(request)) != request
                or operation not in ('snapshot', 'read') or type(signal.get('access_revision')) is not int):
            return
    except (AttributeError, TypeError, ValueError):
        return
    try:
        context = owner.authority_context()
    except (CloudError, KeyError, TypeError):
        return
    config, token, _ = context
    if (signal.get('origin') != config['origin'] or signal.get('account_id') != config['account_id']
            or signal.get('device_id') != config['gateway_id']):
        return
    identity = (owner.account_identity(config), binding)
    generation = owner.access_generations.get(identity, 0)

    def current():
        return (owner.ws is socket and not socket.closed and owner.authority_matches(context)
                and generation == owner.access_generations.get(identity, 0))

    def request_cloud(path, method='GET', value=None):
        return owner.accounts.request(config['origin'], path, method, value, token)

    def process():
        status, ciphertext = 503, ''
        try:
            if not current():
                return
            pin = owner.pin(binding)
            if not pin:
                raise PermissionError
            row = request_cloud('/v1/gateway/bindings/' + binding)
            if (row.get('id') != binding or row.get('gateway_id') != config['gateway_id']
                    or row.get('status') != 'active' or row.get('device_revoked')
                    or row.get('access_revision') != signal['access_revision']
                    or row.get('mobile_public_key') != pin['mobile_public_key']):
                raise PermissionError
            manager = owner.gateway.notifications
            if manager is None:
                raise RuntimeError
            private = decode_key(owner.secret['control_private'])
            remote = decode_key(pin['mobile_public_key'])
            if operation == 'read':
                data = json.loads(open_notice(config['origin'], binding, request, 'read',
                                              private, remote, signal.get('ciphertext')))
                if not isinstance(data, dict) or set(data) not in ({'provider', 'streamId', 'through'},
                        {'provider', 'streamId', 'through', 'host', 'threadId'}):
                    raise ValueError('invalid read marker')
                with owner.access_lock:
                    if not current() or owner.pin(binding) != pin:
                        raise PermissionError
                    manager.mobile.acknowledge(data['provider'], data['streamId'], data['through'],
                        **({'host': data['host'], 'thread_id': data['threadId']} if 'host' in data else {}))
            snapshot = manager.mobile_snapshot(manager.mobile.checkpoint()['cursor'] if operation == 'read' else 0)
            if operation == 'snapshot':
                snapshot = owner.notifications.decorate(config, binding, pin, decode_key(owner.secret['preview_private']), snapshot)
                if owner.gateway.mobile_updates is not None:
                    snapshot['appUpdate'] = owner.gateway.mobile_updates.announcements.catalog(manager.mobile.changed)
            encoded = json.dumps(snapshot, ensure_ascii=False, separators=(',', ':')).encode()
            while len(encoded) > MAX_NOTICE and snapshot['events']:
                snapshot['events'] = snapshot['events'][len(snapshot['events']) // 2 + 1:]
                encoded = json.dumps(snapshot, ensure_ascii=False, separators=(',', ':')).encode()
            ciphertext = seal_notice(config['origin'], binding, request, operation + '_reply', private, remote, encoded)
            status = 200
        except PermissionError:
            status = 403
        except ValueError:
            status = 409
        except CloudError as error:
            status = 403 if error.status in (401, 402, 403) else 503
        except Exception:
            status = 503
        if current() and (status != 200 or owner.pin(binding) == pin):
            try:
                request_cloud('/v1/gateway/notifications/' + binding + '/reply/' + request, 'POST',
                              {'status': status, 'ciphertext': ciphertext})
            except Exception:
                pass

    await asyncio.to_thread(process)
