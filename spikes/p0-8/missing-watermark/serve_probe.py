"""usage: serve_probe.py <rsia binary>

Starts `rsia serve` once on a new data directory, loopback only and with no
token or model configured, stops it, and prints the watermark table.
"""
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path

with tempfile.TemporaryDirectory() as raw:
    data = Path(raw).resolve() / "rsia.sqlite3"
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    command = [sys.argv[1], "serve", "--bind", f"127.0.0.1:{port}",
               "--data", str(data), "--namespace", "probe-ns"]
    print("$ rsia serve --bind 127.0.0.1:<port> --data <new directory>/rsia.sqlite3 --namespace probe-ns")
    server = subprocess.Popen(command, env={"PATH": "/usr/bin:/bin"},
                              stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    try:
        deadline = time.monotonic() + 30
        while True:
            try:
                socket.create_connection(("127.0.0.1", port), timeout=1).close()
                break
            except OSError:
                if server.poll() is not None or time.monotonic() > deadline:
                    raise SystemExit(f"serve did not listen: {server.stderr.read()}")
                time.sleep(0.1)
    finally:
        server.terminate()
        server.wait(timeout=10)
    print("serve listened and was stopped")
    with sqlite3.connect(data) as con:
        rows = con.execute("SELECT namespace,seq,digest FROM revoke_watermark ORDER BY namespace").fetchall()
        state = [row[0] for row in con.execute(
            "SELECT namespace FROM objects UNION SELECT namespace FROM audit "
            "UNION SELECT namespace FROM root_budget_namespaces ORDER BY namespace")]
        counts = con.execute("SELECT (SELECT COUNT(*) FROM objects),(SELECT COUNT(*) FROM audit)").fetchone()
    print(f"namespaces with state: {state} (objects={counts[0]}, audit={counts[1]})")
    print(f"revoke_watermark: {rows}")
    if rows != [("probe-ns", 0, "0" * 64)] or state != ["probe-ns"]:
        raise SystemExit("unexpected watermark table")
