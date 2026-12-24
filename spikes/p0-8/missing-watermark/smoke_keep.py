#!/usr/bin/env python3
"""usage: smoke_keep.py <smoke_cli.py> <rsia-binary>

Runs scripts/smoke_cli.py unchanged, keeping its temporary directories."""
import contextlib, runpy, sys, tempfile


@contextlib.contextmanager
def keep(*args, **kwargs):
    yield tempfile.mkdtemp(prefix=kwargs.get("prefix"), dir=kwargs.get("dir"))


tempfile.TemporaryDirectory = keep
sys.argv = [sys.argv[1], sys.argv[2]]
runpy.run_path(sys.argv[0], run_name="__main__")
