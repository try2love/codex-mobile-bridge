"""Incremental decoding for Codex's length-prefixed JSON stream."""
from bridge.features.sessions.stream_json import (
    JsonLine, JsonReader, StoredString, has_stored_text, iter_wire_json, join_text, json_body,
)


# Fields read as identifiers, routing/permission metadata or file evidence
# retain their original values. Other history leaves are presentation bodies.
_ITEM_METADATA = frozenset({
    'type', 'kind', 'id', 'turnId', 'itemId', 'call_id', 'clientId', 'client_id',
    'clientUserMessageId', 'status', 'phase', 'timestamp', 'path', 'mimeType',
    'tool', 'toolName', 'server', 'name', 'model', 'effort', 'project_id',
    'attached_thread_parent_id', 'diff', 'unified_diff',
})


class FrameReader(JsonReader):
    """Retain the original JSON container paths for revisions and patches."""

    def __init__(self, sock, length, chunk, *, native_rpc=False):
        super().__init__(sock, length, chunk)
        self.native_rpc = native_rpc

    @staticmethod
    def is_patch(path):
        return len(path) == 4 and path[:3] == ('params', 'change', 'patches')

    def child_path(self, path, key):
        if key == 'value' and self.is_patch(path):
            return ('pending-patch-value',)
        return path + (key,)

    def object_value(self, path, value):
        if self.is_patch(path) and 'value' in value:
            value['value'] = self.resolve_patch_value(value['value'], self.patch_target(value.get('path')))
        return value

    def history_leaf(self, path):
        if path[:1] == ('pending-patch-value',):
            return True
        snapshot = ('params', 'change', 'conversationState')
        if self.native_rpc:
            if path[:2] == ('result', 'thread'):
                path = (*snapshot, *path[2:])
            elif path[:2] == ('result', 'turn'):
                path = (*snapshot, 'turns', 0, *path[2:])
            elif path[:2] == ('result', 'data') and len(path) >= 4 and isinstance(path[2], int):
                if path[3] == 'item':
                    path = (*snapshot, 'turns', 0, 'items', path[2], *path[4:])
                elif path[3] == 'items':
                    path = (*snapshot, 'turns', path[2], *path[3:])
            elif path[:2] == ('params', 'item'):
                path = (*snapshot, 'turns', 0, 'items', 0, *path[2:])
            elif path[:2] == ('params', 'turn'):
                path = (*snapshot, 'turns', 0, *path[2:])
        if path[:3] != snapshot or path[3:4] not in (('turns',), ('turnHistory',)):
            return False
        if 'items' not in path and 'input' not in path:
            return False
        if path[-1] in ('url', 'imageUrl', 'image_url'):
            return 'data-url'
        return path[-1] not in _ITEM_METADATA

    @staticmethod
    def patch_target(value):
        if isinstance(value, str):
            value = [part.replace('~1', '/').replace('~0', '~') for part in value.split('/')[1:]]
        if isinstance(value, (list, tuple)) and all(type(part) in (str, int) for part in value):
            return ('params', 'change', 'conversationState', *value)
        return ()

    def resolve_patch_value(self, value, path):
        if isinstance(value, StoredString):
            retain = self.history_leaf(path)
            if retain and (retain != 'data-url' or value.startswith('data:')):
                return value
            return value.read(value.size)
        if isinstance(value, dict):
            return {key: self.resolve_patch_value(part, path + (key,)) for key, part in value.items()}
        if isinstance(value, list):
            return [self.resolve_patch_value(part, path + (i,)) for i, part in enumerate(value)]
        return value
