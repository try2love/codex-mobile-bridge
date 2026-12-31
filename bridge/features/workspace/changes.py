"""Payload-free hints for bounded sets of paths from an authorized local view."""
from contextlib import ExitStack
from itertools import islice
import os
from pathlib import Path
import stat
import time

from bridge.platforms.file_events import file_events
from .workspace import Workspace, _has_git_component, _windows_reparse_point, metadata_stamp as stamp


# An open panel must not exhaust native handles even in a repository with
# many changes. Directory entries not armed individually still get checked
# at idle intervals. Git reads and directory enumeration never run here.
MAX_FILES = 200
MAX_HANDLES = 32


def safe_directory(path):
    root = Path(path.anchor)
    return Workspace(root).directory(path.relative_to(root).parts)


def metadata(path, names, *, directory=True):
    with safe_directory(path) as (_, fd):
        current = os.fstat(fd) if fd is not None else path.stat()
        values = []
        for name in names:
            try:
                item = (os.stat(name, dir_fd=fd, follow_symlinks=False) if fd is not None
                        else (path / name).lstat())
                values.append(stamp(item))
            except FileNotFoundError:
                values.append(None)
        return (stamp(current) if directory else stamp(current)[:2]), tuple(values)


def group(path, names, *, directory=True):
    names = tuple(dict.fromkeys(names))[:MAX_FILES]
    return path, names, metadata(path, names, directory=directory)


def nested_branch(control, head):
    # Read HEAD once while preparing the view. Probes only stat the saved paths.
    if not head or not stat.S_ISREG(head[2]) or head[3] > 4096:
        return None
    with safe_directory(control) as (directory, fd):
        with os.fdopen(Workspace.open_file(directory, fd, 'HEAD', os.O_RDONLY), 'rb') as stream:
            if stamp(os.fstat(stream.fileno())) != head:
                return None
            value = stream.read(4097)
    prefix = b'ref: refs/heads/'
    if len(value) > 4096 or not value.startswith(prefix):
        return None
    parts = Workspace.parts(os.fsdecode(value[len(prefix):].rstrip(b'\r\n')))
    if not 1 < len(parts) <= MAX_HANDLES or _has_git_component(parts) or any(' ' in part for part in parts):
        return None
    # A packed branch may lack its deepest directories until the next commit.
    heads = control / 'refs/heads'
    while len(parts) > 1:
        try:
            return group(heads.joinpath(*parts[:-1]), [parts[-1]], directory=False)
        except FileNotFoundError:
            parts.pop()
    return None


def git_groups(root, visits, history=False):
    """Observe the local worktree only. Never follow external Git directories."""
    control = root / '.git'
    if root == root.parent or control.is_symlink() or _windows_reparse_point(control):
        return ()
    groups = []
    if control.is_dir():
        names = ['HEAD', 'packed-refs']
        if not history:
            names.extend(('index', 'MERGE_HEAD', 'CHERRY_PICK_HEAD', 'REVERT_HEAD'))
        control_group = group(control, names, directory=False)
        groups.append(control_group)
        try:
            groups.append(group(control / 'refs/heads', ()))
        except FileNotFoundError:
            pass
        try:
            _, _, (_, files) = control_group
            branch = nested_branch(control, files[0])
            if branch:
                groups.append(branch)
        except (OSError, ValueError):
            pass  # An unsafe or unreadable ref does not disable the HEAD watch.
    elif history or not control.is_file():
        return ()
    # A linked worktree's Git file may point outside its authorized root.
    # Only its local working files participate in passive observation.
    if not history:
        if not any(path == root for path, _ in visits):
            # Only a small sample from the explicitly opened project's root.
            # No descent, no ignored-tree scan, no warming other projects.
            with safe_directory(root) as (_, fd):
                with os.scandir(fd if fd is not None else root) as children:
                    visits.append((root, [e.name for e in islice(children, MAX_HANDLES)
                                          if not e.name.startswith('.')]))
        for path, files in visits:
            try:
                groups.append(group(path, files[:MAX_HANDLES]))
            except OSError:
                continue
    return tuple(groups)


def visible_changes(root, entries, groups):
    """Prioritize the visible Git page, including edited files in nested directories."""
    if not groups:
        return groups
    by_parent = {}
    for entry in entries[:MAX_HANDLES]:
        try:
            parts = Workspace.parts(entry['path'].rstrip('/'))
        except (PermissionError, ValueError):
            continue
        if not parts or _has_git_component(parts):
            continue
        parent = root.joinpath(*parts[:-1])
        if parent in by_parent or len(by_parent) < 4:
            by_parent.setdefault(parent, []).append(parts[-1])
    # Preserve evidence from before the scan for anything already observed.
    focused = []
    rest = []
    for path, names, proof in groups:
        wanted = by_parent.pop(path, None)
        if not wanted:
            rest.append((path, names, proof))
            continue
        known = dict(zip(names, proof[1]))
        extra = [name for name in wanted if name not in known]
        try:
            if extra:
                known.update(zip(extra, metadata(path, extra)[1]))
        except (OSError, ValueError):
            pass
        ordered = tuple(dict.fromkeys(n for n in (*wanted, *names) if n in known))
        focused.append((path, ordered, (proof[0], tuple(known[n] for n in ordered))))
    for path, names in by_parent.items():
        try:
            focused.append(group(path, names))
        except (OSError, ValueError):
            continue
    return tuple(focused + rest)


class WorkspaceWatch:
    """Wait for native hints, recheck metadata and collapse bursts to a single revision."""
    def __init__(self, lookup):
        self.lookup = lookup
        self.resources = ExitStack()
        self.plan = None
        self.revision = 0
        self.deadline = 0
        self.next_check = 0

    def arm(self, plan):
        self.close()
        self.plan = plan
        self.pending = False
        self.next_check = 0
        paths = []
        directories = []
        for parent, names, proof in plan.groups:
            with safe_directory(parent) as (_, fd):
                current = os.fstat(fd) if fd is not None else parent.stat()
                if stamp(current)[:2] != proof[0][:2]:
                    raise PermissionError('Directory changed')
            directories.append(parent)
            for name, info in zip(names, proof[1]):
                if len(paths) >= MAX_HANDLES: break
                if info and stat.S_ISREG(info[2]):
                    paths.append(parent / name)
        try:
            self.wait, _ = self.resources.enter_context(file_events(paths, directories=directories))
        except (AttributeError, ValueError, OSError):
            self.wait = time.sleep
        self.delay = min(2., max(.08, plan.cost * 2))
        self.idle = min(30., max(4., plan.cost * 30))

    def probe(self):
        plan = self.lookup()
        now = time.monotonic()
        first = plan is not self.plan
        if first:
            try:
                self.arm(plan)
            except (ValueError, OSError):
                # The parent vanished or was replaced before subscription.
                # Have the authenticated reader re-evaluate the path.
                self.close()
                self.pending = True
                self.revision += 1
                return self.revision
        if self.pending or now < max(self.deadline, self.next_check):
            return self.revision
        self.next_check = now + self.idle
        # Cap the cost of unrelated native wakeups, e.g. Git lock churn.
        if not first:
            self.deadline = now + self.delay
        try:
            changed = any(metadata(path, names, directory=len(proof[0]) > 2) != proof
                          for path, names, proof in plan.groups)
        except (OSError, ValueError):
            changed = True
        if changed and self.lookup() is plan:
            self.pending = True
            self.revision += 1
            self.deadline = now + self.delay
            self.close()
        return self.revision

    def __call__(self, previous, timeout):
        if self.pending:
            time.sleep(min(.2, timeout))
            return
        # Bound release latency without polling the filesystem on each wake.
        before = time.monotonic()
        try:
            self.wait(timeout)
        except OSError:
            self.close()
            self.wait = time.sleep
        if time.monotonic() - before < timeout:
            self.next_check = 0
            remaining = min(timeout, self.deadline - time.monotonic())
            if remaining > 0:
                time.sleep(remaining)

    def close(self):
        self.resources.close()
