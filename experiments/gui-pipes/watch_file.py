"""macOS vnode notifications for a single atomically replaced spool file."""
from contextlib import closing
import os
import select
import sys
import time


def watch(path):
    # The directory survives rename-over. Filter sibling activity by the
    # identity of the currently published file. Register before initial read.
    directory = os.open(os.path.dirname(path), os.O_RDONLY)
    with closing(select.kqueue()) as queue:
        queue.control([
            select.kevent(directory, filter=select.KQ_FILTER_VNODE,
                          flags=select.KQ_EV_ADD | select.KQ_EV_CLEAR,
                          fflags=select.KQ_NOTE_WRITE | select.KQ_NOTE_DELETE | select.KQ_NOTE_RENAME),
            select.kevent(0, filter=select.KQ_FILTER_READ, flags=select.KQ_EV_ADD)
        ], 0)
        if not os.path.samestat(os.fstat(directory),os.stat(os.path.dirname(path))):
            raise RuntimeError("publication directory replaced during registration")
        prior = object()
        last=time.monotonic()
        while True:
            try:
                stat = os.stat(path)
                version = (stat.st_ino, stat.st_mtime_ns, stat.st_size)
            except FileNotFoundError:
                version = None
            if version != prior:
                prior = version
                last=time.monotonic()
                print("changed", flush=True)
                # At most one wake outstanding. A reader can miss intermediate
                # publications, but always rechecks the latest replacement.
                if not sys.stdin.readline():
                    return
                continue
            events=queue.control(None, 2, 1.0)
            if not events or time.monotonic()-last>=1:
                last=time.monotonic()
                print("alive",flush=True)
                if not sys.stdin.readline():
                    return
            for event in events:
                if event.ident == 0 or event.fflags & (select.KQ_NOTE_DELETE | select.KQ_NOTE_RENAME):
                    return


if __name__=="__main__":
    try:
        watch(sys.argv[1])
    except BrokenPipeError:
        pass
