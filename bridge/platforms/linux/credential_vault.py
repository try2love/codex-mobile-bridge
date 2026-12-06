"""Native Secret Service items, retaining the Go client's collection choice."""
from contextlib import closing, contextmanager


_LOGIN_COLLECTION_PATH = '/org/freedesktop/secrets/collection/login'
_AMBIGUOUS_ERROR = '原生登录凭据存在多个匹配项，请先在原客户端处理'
_MISSING_BACKEND_ERROR = (
    '当前 Linux 环境缺少 Secret Service 凭据库支持'
    '（请安装 python3-secretstorage 或 python3-gi 与 gir1.2-secret-1）'
)


def _item_label(service, user):
    return "Password for '%s' on '%s'" % (user, service)


@contextmanager
def target(service, user):
    import secretstorage
    with closing(secretstorage.dbus_init()) as connection:
        try:
            collection = secretstorage.Collection(connection, _LOGIN_COLLECTION_PATH)
        except secretstorage.ItemNotFoundException:
            collection = secretstorage.get_default_collection(connection)
        collection.ensure_not_locked()
        items = list(collection.search_items({'service': service, 'username': user}))
        if len(items) > 1:
            raise ValueError(_AMBIGUOUS_ERROR)
        item = items[0] if items else None
        if item:
            item.ensure_not_locked()
        yield collection, item


def _load_secretstorage():
    try:
        import secretstorage
        return secretstorage
    except ImportError:
        return None


def _load_gi_secret():
    try:
        import gi
        gi.require_version('Secret', '1')
        from gi.repository import GLib, Secret
        return GLib, Secret
    except (ImportError, ValueError):
        return None


def _gi_open(Secret, service, user):
    """通过 libsecret GI 打开 login 集合（不存在时回退默认集合），锁定或多匹配均失败关闭。"""
    service_proxy = Secret.Service.get_sync(Secret.ServiceFlags.LOAD_COLLECTIONS, None)
    if service_proxy is None:
        raise ValueError('无法连接系统凭据服务，请检查桌面密钥环状态')
    collections = service_proxy.get_collections()
    collection = next((col for col in collections if col.get_object_path() == _LOGIN_COLLECTION_PATH), None)
    if collection is None:
        collection = Secret.Collection.for_alias_sync(
            service_proxy, Secret.COLLECTION_DEFAULT, Secret.CollectionFlags.LOAD_ITEMS, None
        )
    if collection is None:
        raise ValueError('未找到可用的系统凭据集合，请先在原客户端登录')
    if collection.get_locked():
        raise ValueError('系统凭据库已锁定，请先在桌面环境中解锁')
    schema = Secret.Schema.new(
        'org.freedesktop.Secret.Generic',
        Secret.SchemaFlags.DONT_MATCH_NAME,
        {'service': Secret.SchemaAttributeType.STRING, 'username': Secret.SchemaAttributeType.STRING},
    )
    items = collection.search_sync(
        schema,
        {'service': service, 'username': user},
        Secret.SearchFlags.ALL | Secret.SearchFlags.LOAD_SECRETS,
        None,
    )
    if len(items) > 1:
        raise ValueError(_AMBIGUOUS_ERROR)
    item = items[0] if items else None
    if item is not None and item.get_locked():
        raise ValueError('原生登录凭据已锁定，请先在桌面环境中解锁')
    return collection, schema, item


def _gi_read(GLib, Secret, service, user):
    try:
        _, _, item = _gi_open(Secret, service, user)
        if item is None:
            return None
        secret = item.get_secret()
        if secret is None:
            item.load_secret_sync(None)
            secret = item.get_secret()
        if secret is None:
            return None
        raw = secret.get()
        return bytes(raw) if isinstance(raw, (bytes, bytearray)) else str(raw).encode('utf-8')
    except GLib.Error as exc:
        raise ValueError(f'读取系统凭据失败：{exc.message}') from exc


def _gi_write(GLib, Secret, service, user, value):
    try:
        collection, schema, item = _gi_open(Secret, service, user)
        if value is None:
            if item is not None:
                if not item.delete_sync(None):
                    raise ValueError('删除系统凭据失败')
            return
        # PyGObject Secret.Value.new 只接受 UTF-8 字符串参数；传入 bytes 会抛出 TypeError
        text = bytes(value).decode('utf-8') if isinstance(value, (bytes, bytearray)) else str(value)
        secret_value = Secret.Value.new(text, -1, 'text/plain')
        if item is not None:
            if not item.set_secret_sync(secret_value, None):
                raise ValueError('更新系统凭据失败')
            return
        Secret.Item.create_sync(
            collection, schema, {'service': service, 'username': user},
            _item_label(service, user), secret_value, Secret.ItemCreateFlags.REPLACE, None,
        )
    except GLib.Error as exc:
        raise ValueError(f'写入系统凭据失败：{exc.message}') from exc


def read(service, user):
    if _load_secretstorage() is not None:
        with target(service, user) as (_, item):
            return item.get_secret() if item else None
    gi_secret = _load_gi_secret()
    if gi_secret is not None:
        return _gi_read(*gi_secret, service, user)
    raise ValueError(_MISSING_BACKEND_ERROR)


def write(service, user, value):
    if _load_secretstorage() is not None:
        with target(service, user) as (collection, item):
            if value is None:
                if item:
                    item.delete()
            elif item:
                item.set_secret(value)
            else:
                collection.create_item(
                    _item_label(service, user),
                    {'service': service, 'username': user},
                    value,
                    replace=True,
                )
        return
    gi_secret = _load_gi_secret()
    if gi_secret is not None:
        _gi_write(*gi_secret, service, user, value)
        return
    raise ValueError(_MISSING_BACKEND_ERROR)
