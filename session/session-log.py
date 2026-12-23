#!/usr/bin/env python3
"""Bound the live launcher log, retaining the previous segment on rotation.

The launcher and the UI write into this process: if it ended, their next line would kill them (SIGPIPE, or a panic in
`eprintln!`). So a full disk or an unwritable log only loses lines; reading goes on until the writers are gone.
"""
import os
import sys

LIMIT = 4 * 1024 * 1024


class Log:
    def __init__(self, path, limit=LIMIT):
        self.path, self.limit = path, limit
        self.output, self.size = None, 0

    def _ready(self):
        if self.output and self.size >= self.limit:
            self.output.close()
            self.output = None
            os.replace(self.path, self.path + ".old")
        if not self.output:
            self.output = open(self.path, "ab", buffering=0)
            self.size = self.output.tell()

    def write(self, chunk):
        view = memoryview(chunk)
        while view:
            try:
                self._ready()
                # a nearly full disk accepts only a part; at least one byte, so that a log over the limit cannot stall
                written = self.output.write(view[:max(1, self.limit - self.size)])
            except OSError:
                return  # lost; the next chunk tries again
            if not written:
                return
            self.size += written
            view = view[written:]


def main():
    log = Log(sys.argv[1])
    # Read bounded chunks even if a child writes an exceptionally long line.
    while chunk := sys.stdin.buffer.read1(65536):
        log.write(chunk)


if __name__ == "__main__":
    main()
