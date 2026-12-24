#!/usr/bin/env bash
# Re-runs every piece of evidence on a throwaway worktree of the baseline.
# usage: run.sh <repository root> [0009 DDL file] [0010 DDL file]
# The two DDL files are private inputs; without them the DDL arms are skipped.
# Ends with "ALL EXPECTED RESULTS REPRODUCED" and exit code 0.
# With EVIDENCE_OUT=<directory> set, the evidence files are written there.
set -euo pipefail
[ -z "${EVIDENCE_OUT:-}" ] || EVIDENCE_OUT=$(mkdir -p "$EVIDENCE_OUT" && cd "$EVIDENCE_OUT" && pwd)
REPO=$(cd "$1" && pwd)
abs() { [ -z "$1" ] || echo "$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"; }
DDL9=$(abs "${2:-}")
DDL10=$(abs "${3:-}")
HERE=$(cd "$(dirname "$0")" && pwd)
BASE_REV=df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6
TMP=$(mktemp -d)
TREE=$TMP/tree
trap 'git -C "$REPO" worktree remove --force "$TREE" >/dev/null 2>&1 || true; rm -rf "$TMP"' EXIT
git -C "$REPO" worktree add --detach -q "$TREE" "$BASE_REV"
export CARGO_TARGET_DIR="$TREE/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 PYTHONDONTWRITEBYTECODE=1
PY=python3.12
cat > "$TMP/e2e.py" <<'PROBE_EOF'
"""End-to-end retreat probe with the real `rsia` binary and restore script.

usage: e2e.py <repo root> <rsia binary> <startup_gate_v42 test binary> [0009 DDL file]
"""
import hashlib, json, os, shutil, socket, sqlite3, subprocess, sys, tempfile, time, urllib.request
from pathlib import Path

ROOT = Path(sys.argv[1]).resolve()
BINARY = str(Path(sys.argv[2]).resolve())
SCRIPT = ROOT / "scripts/restore_backup.py"
HELPER = str(Path(sys.argv[3]).resolve())
DDL = Path(sys.argv[4]).read_text() if len(sys.argv) > 4 else None
ADMIN = "probe-admin-token-0123456789"
AGENT = "probe-agent-token-0123456789"
BASE = Path(tempfile.mkdtemp(prefix="retreat-")).resolve()
os.umask(0o077)


def show(text):
    print(text.replace(str(BASE), "$TMP").replace(str(ROOT), "$ROOT"))


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def env(**extra):
    clean = {k: v for k, v in os.environ.items() if not k.startswith("RSIA_") and "proxy" not in k.lower()}
    return {**clean, "PYTHONDONTWRITEBYTECODE": "1", **extra}


def serve(data, *extra):
    """Start serve; returns (process, port, stderr lines, listening)."""
    port = free_port()
    p = subprocess.Popen([BINARY, "serve", "--bind", f"127.0.0.1:{port}", "--data", str(data), *extra],
                         stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True,
                         env=env(RSIA_ADMIN_TOKEN=ADMIN, RSIA_HTTP_TOKEN=AGENT))
    lines = []
    for line in p.stderr:
        lines.append(line.rstrip())
        if "listening on" in line:
            return p, port, lines, True
    p.wait(timeout=30)
    return p, port, lines, False


def stop(p):
    if p.poll() is None:
        p.terminate()
        p.wait(timeout=30)


def tree(directory):
    return {str(f.relative_to(directory)): hashlib.sha256(f.read_bytes()).hexdigest()
            for f in sorted(directory.rglob("*")) if f.is_file()}


def tree_diff(a, b):
    return {"changed": sorted(k for k in a if k in b and a[k] != b[k]),
            "added": sorted(set(b) - set(a)), "removed": sorted(set(a) - set(b))}


def delta_for(backup, path):
    raw = (backup / "backup-manifest.json").read_bytes()
    path.write_text(json.dumps({"schema_version": "rsia.revoke_delta.v1",
        "base_manifest_sha256": hashlib.sha256(raw).hexdigest(),
        "namespaces": [{"namespace": m["namespace"], "base_seq": m["seq"], "base_digest": m["digest"], "events": [],
                        "latest_seq": m["seq"], "latest_digest": m["digest"]} for m in json.loads(raw)["watermarks"]]}))
    return path


def restore(label, backup, anchor, name):
    dest = BASE / name
    delta = delta_for(backup, BASE / f"{name}-delta.json")
    before = tree(anchor.parent)
    r = subprocess.run([sys.executable, str(SCRIPT), "--backup", str(backup), "--dest", str(dest),
                        "--revoke-delta", str(delta), "--trusted-revocations-db", str(anchor)],
                       capture_output=True, text=True, timeout=120, env=env())
    show(f"[{label}] restore_backup.py exit={r.returncode} stdout={r.stdout.strip()!r} stderr={r.stderr.strip()!r}")
    show(f"[{label}]   dest exists={dest.exists()} trusted directory diff={tree_diff(before, tree(anchor.parent))}")
    return dest if r.returncode == 0 else None


def start_report(label, data, *extra):
    p, port, lines, listening = serve(data, *extra)
    health = None
    if listening:
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        health = opener.open(urllib.request.Request(f"http://127.0.0.1:{port}/v1/health",
            headers={"Authorization": f"Bearer {AGENT}"}), timeout=10).status
    stop(p)
    show(f"[{label}] rsia serve listening={listening} exit={None if listening else p.returncode} health_http={health}")
    for line in lines:
        if "listening on" not in line:
            show(f"[{label}]   stderr: {line}")


def backup_create(data, name, label):
    p, port, lines, listening = serve(data)
    assert listening, lines
    try:
        request = BASE / f"{name}.json"
        request.write_text(json.dumps({"schema_version": "rsia.management.backup_create.v1",
                                       "request_key": name, "relative_name": name}))
        def manage(*args):
            r = subprocess.run([BINARY, "manage", *args, "--url", f"http://127.0.0.1:{port}"], capture_output=True,
                               text=True, timeout=60, env=env(RSIA_MANAGEMENT_TOKEN=ADMIN))
            return r.returncode, r.stdout.strip(), r.stderr.strip()
        code, out, err = manage("backup.create", "--request-file", str(request))
        if code:
            show(f"[{label}] manage backup.create exit={code} {out} {err}")
            return None
        accepted = json.loads(out)
        job_id = accepted.get("job_id") or accepted.get("id") or accepted["job"]["id"]
        for _ in range(200):
            status = json.loads(manage("job.status", "--job-id", job_id)[1])
            job = status.get("job", status)
            if job.get("state") in ("succeeded", "failed", "blocked", "cancelled"):
                break
            time.sleep(0.05)
        show(f"[{label}] backup.create job state={job.get('state')} error_code={job.get('error_code')}")
        return data.parent / "backups" / name if job.get("state") == "succeeded" else None
    finally:
        stop(p)


def job_state(database):
    with sqlite3.connect(database.resolve().as_uri() + "?mode=ro", uri=True) as con:
        return [(json.loads(b)["operation"], json.loads(b)["state"]) for (b,) in
                con.execute("SELECT body FROM objects WHERE kind='job' ORDER BY id")]


def offline_backup(live, name):
    """A backup written by this probe while serve is stopped (VACUUM INTO + manifest), not a management job."""
    directory = BASE / name
    directory.mkdir(mode=0o700)
    target = directory / "rsia.sqlite3"
    with sqlite3.connect(live) as con:
        con.execute("VACUUM INTO ?", (str(target),))
        migrations = [{"version": v, "description": d, "checksum_hex": bytes(c).hex(), "success": bool(s)}
                      for v, d, c, s in con.execute("SELECT version,description,checksum,success FROM _sqlx_migrations ORDER BY version")]
        marks = [{"namespace": n, "seq": s, "digest": d}
                 for n, s, d in con.execute("SELECT namespace,seq,digest FROM revoke_watermark ORDER BY namespace")]
    os.chmod(target, 0o600)
    data = target.read_bytes()
    (directory / "backup-manifest.json").write_text(json.dumps({"schema_version": "rsia.backup.v2", "complete": True,
        "database": {"path": "rsia.sqlite3", "sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)},
        "blobs": [], "migrations": migrations, "watermarks": marks, "created_at": int(time.time())}))
    return directory


def upgrade(source, name, ddl=None):
    """Copy of the stopped data directory plus a 9th migration: a ledger row with a synthetic checksum
    and either an empty table of this probe's own or the DDL file given on the command line."""
    directory = BASE / name
    shutil.copytree(source, directory)
    con = sqlite3.connect(directory / "rsia.sqlite3", isolation_level=None)
    if ddl:
        con.execute("PRAGMA foreign_keys=ON")
        con.executescript("BEGIN;\n" + ddl + "\nCOMMIT;")
    else:
        con.execute("CREATE TABLE synthetic_migration_9(id TEXT PRIMARY KEY)")
    con.execute("INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(9,'synthetic 9',1,?,-1)",
                (hashlib.sha384(b"synthetic-9").digest(),))
    con.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    con.close()
    show(f"[preset] upgraded directory files before any old program touches it: {sorted(tree(directory))}")
    return directory


def helper(step, database):
    r = subprocess.run([HELPER, "--ignored", "--exact", "probe_helper", "--nocapture"], capture_output=True, text=True,
                       timeout=120, env=env(RSIA_PROBE_STEP=step, RSIA_PROBE_DB=str(database)))
    reason = [line for line in (r.stdout + r.stderr).splitlines() if "Conflict(" in line or "Invalid(" in line]
    show(f"[F] direct Store helper step={step} exit={r.returncode} {reason[0].strip() if reason else ''}")


def direct_backup_arm():
    """Direct Store::backup (no management job), with a blob, on an instance with no watermark row."""
    directory = BASE / "fresh"
    directory.mkdir(mode=0o700)
    database = directory / "rsia.sqlite3"
    start_report("F init", database)
    helper("backup", database)
    helper("seed", database)
    helper("backup", database)
    con = sqlite3.connect(database, isolation_level=None)
    missing = [n for (n,) in con.execute(
        "SELECT namespace FROM (SELECT namespace FROM objects UNION SELECT namespace FROM audit "
        "UNION SELECT namespace FROM root_budget_namespaces) WHERE namespace NOT IN (SELECT namespace FROM revoke_watermark)")]
    for namespace in missing:
        con.execute("INSERT INTO revoke_watermark(namespace,seq,digest) VALUES(?,0,?)", (namespace, "0" * 64))
    con.close()
    show(f"[F] offline step: inserted level-0 watermark rows for {missing}")
    helper("backup", database)
    backup = directory / "backups" / "direct"
    manifest = json.loads((backup / "backup-manifest.json").read_text())
    show(f"[F] manifest blobs={len(manifest['blobs'])} watermarks={[(m['namespace'], m['seq']) for m in manifest['watermarks']]}")
    anchor = upgrade(directory, "fresh-upgraded") / "rsia.sqlite3"
    restored = restore("F restore: direct backup, trusted=upgraded directory", backup, anchor, "restored-fresh")
    if not restored:
        return
    show(f"[F] blobs in restored directory={len([f for f in (restored / 'blobs').rglob('*') if f.is_file()])}")
    start_report("F first start, trusted=upgraded", restored / "rsia.sqlite3", "--trusted-revocations-db", str(anchor))
    if not (restored / "restore.admission.json").exists():
        return
    p, port, lines, listening = serve(restored / "rsia.sqlite3")
    try:
        request = BASE / "revoke.json"
        request.write_text(json.dumps({"schema_version": "rsia.management.source_revoke.v1", "request_key": "first",
                                       "source_kind": "run", "source_id": "probe-run"}))
        r = subprocess.run([BINARY, "manage", "source.revoke", "--request-file", str(request), "--url",
                            f"http://127.0.0.1:{port}"], capture_output=True, text=True, timeout=60,
                           env=env(RSIA_MANAGEMENT_TOKEN=ADMIN))
        show(f"[F] first revocation on the restored instance: manage source.revoke exit={r.returncode}")
        for _ in range(100):
            with sqlite3.connect(restored / "rsia.sqlite3") as con:
                marks = con.execute("SELECT namespace,seq FROM revoke_watermark").fetchall()
            if marks[0][1]:
                break
            time.sleep(0.05)
        show(f"[F] watermarks after first revocation={marks}")
    finally:
        stop(p)


def product_revocation_probe():
    """Revoke through the product entry point after a backup, then replay that revocation from a delta."""
    fresh = BASE / "fresh"
    backup = fresh / "backups" / "direct"
    live = BASE / "revoked-live"
    shutil.copytree(fresh, live)
    database = live / "rsia.sqlite3"
    p, port, lines, listening = serve(database)
    try:
        request = BASE / "revoke-live.json"
        request.write_text(json.dumps({"schema_version": "rsia.management.source_revoke.v1", "request_key": "after-backup",
                                       "source_kind": "run", "source_id": "probe-run"}))
        r = subprocess.run([BINARY, "manage", "source.revoke", "--request-file", str(request), "--url",
                            f"http://127.0.0.1:{port}"], capture_output=True, text=True, timeout=60,
                           env=env(RSIA_MANAGEMENT_TOKEN=ADMIN))
        show(f"[R] source.revoke on the live directory after the backup exit={r.returncode}")
        for _ in range(100):
            with sqlite3.connect(database) as con:
                row = con.execute("SELECT body FROM objects WHERE namespace='default' AND kind='tombstone'").fetchone()
            if row:
                break
            time.sleep(0.05)
    finally:
        stop(p)
    manifest_raw = (backup / "backup-manifest.json").read_bytes()
    (base,) = json.loads(manifest_raw)["watermarks"]
    tomb = json.loads(row[0])
    delta = BASE / "revoke-events-delta.json"
    delta.write_text(json.dumps({"schema_version": "rsia.revoke_delta.v1",
        "base_manifest_sha256": hashlib.sha256(manifest_raw).hexdigest(),
        "namespaces": [{"namespace": base["namespace"], "base_seq": base["seq"], "base_digest": base["digest"],
                        "latest_seq": tomb["watermark_seq"], "latest_digest": tomb["watermark_digest"],
                        "events": [{"seq": tomb["watermark_seq"], "previous_digest": base["digest"], "digest": tomb["watermark_digest"],
                                    "source_kind": tomb["source_kind"], "source_id": tomb["id"],
                                    "tombstone_digest": hashlib.sha256(row[0].encode()).hexdigest(),
                                    "reason": tomb["reason"], "created_at": tomb["created_at"]}]}]}))
    def attempt(label, anchor, name):
        dest = BASE / name
        r = subprocess.run([sys.executable, str(SCRIPT), "--backup", str(backup), "--dest", str(dest), "--revoke-delta",
                            str(delta), "--trusted-revocations-db", str(anchor)], capture_output=True, text=True,
                           timeout=120, env=env())
        show(f"[{label}] restore with 1 revocation event exit={r.returncode} stdout={r.stdout.strip()!r} "
             f"stderr={r.stderr.strip()!r} dest exists={dest.exists()}")
    attempt("R1 trusted=live directory as the product left it", database, "restored-revoked")
    control = BASE / "revoked-without-job"
    shutil.copytree(live, control)
    with sqlite3.connect(control / "rsia.sqlite3") as con:
        con.execute("DELETE FROM objects WHERE kind='job'")
    attempt("R2 control: same database with the job object deleted", control / "rsia.sqlite3", "restored-control-r")


def pending_wal_probe(data_dir):
    """An upgraded database whose WAL was never merged, opened by the old binary."""
    source = BASE / "wal-source"
    shutil.copytree(data_dir, source)
    con = sqlite3.connect(source / "rsia.sqlite3", isolation_level=None)
    con.execute("PRAGMA wal_autocheckpoint=0")
    con.execute("CREATE TABLE synthetic_migration_9(id TEXT PRIMARY KEY)")
    con.execute("INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(9,'synthetic 9',1,?,-1)",
                (hashlib.sha384(b"synthetic-9").digest(),))
    left = BASE / "wal-left"
    shutil.copytree(source, left)
    con.close()
    def state():
        files = {f: (left / f).stat().st_size for f in tree(left) if f.startswith("rsia.sqlite3")}
        main = hashlib.sha256((left / "rsia.sqlite3").read_bytes()).hexdigest()[:16]
        return f"files={files} main_sha256={main}"
    def merged_view():
        probe = BASE / "wal-view"
        shutil.copytree(left, probe)
        with sqlite3.connect(probe / "rsia.sqlite3") as view:
            rows = [v for (v,) in view.execute("SELECT version FROM _sqlx_migrations ORDER BY version")]
        shutil.rmtree(probe)
        return rows
    show(f"[W] before: {state()} ledger={merged_view()}")
    start_report("W old binary on upgraded directory with unmerged WAL", left / "rsia.sqlite3")
    show(f"[W] after:  {state()} ledger={merged_view()}")


try:
    data_dir = BASE / "data"
    data_dir.mkdir(mode=0o700)
    data = data_dir / "rsia.sqlite3"
    start_report("init", data)
    show("[A] new instance, nothing preset:")
    backup_create(data, "no-watermark", "A")
    with sqlite3.connect(data) as con:
        show(f"[preset] journal_mode={con.execute('PRAGMA journal_mode').fetchone()[0]}; inserting revoke_watermark row for namespace 'default'")
        con.execute("INSERT OR IGNORE INTO revoke_watermark(namespace,seq,digest) VALUES('default',1,?)",
                    (hashlib.sha256(b"probe-watermark").hexdigest(),))
    managed = backup_create(data, "managed", "B")
    show(f"[B] job states in the backup database: {job_state(managed / 'rsia.sqlite3')}")
    show(f"[B] job states in the live database:   {job_state(data)}")
    restore("B1 backup.create backup, trusted=live directory, no upgrade", managed, data, "restored-managed")

    offline = offline_backup(data, "offline-backup")
    upgraded = upgrade(data_dir, "upgraded")
    anchor = upgraded / "rsia.sqlite3"
    before = tree(upgraded)
    start_report("C1 old binary on upgraded directory", anchor)
    show(f"[C1]   upgraded directory diff={tree_diff(before, tree(upgraded))}")
    restored = restore("C2 offline backup, trusted=upgraded directory", offline, anchor, "restored-upgraded")
    control = restore("C3 control: offline backup, trusted=not-upgraded directory", offline, data, "restored-control")
    worked = BASE / "upgraded-with-job"
    shutil.copytree(data_dir, worked)
    backup_create(worked / "rsia.sqlite3", "later-job", "E")
    with sqlite3.connect(worked / "rsia.sqlite3") as con:
        con.execute("CREATE TABLE synthetic_migration_9(id TEXT PRIMARY KEY)")
        con.execute("INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(9,'synthetic 9',1,?,-1)",
                    (hashlib.sha384(b"synthetic-9").digest(),))
    restore("E1 offline backup, trusted=upgraded directory with one later management job", offline,
            worked / "rsia.sqlite3", "restored-after-job")
    if DDL:
        real = upgrade(data_dir, "upgraded-real-ddl", DDL) / "rsia.sqlite3"
        real_restored = restore("H offline backup, trusted=upgraded directory with the given 0009 DDL", offline, real,
                                "restored-real-ddl")
        if real_restored:
            start_report("H first start, trusted=upgraded with the given 0009 DDL", real_restored / "rsia.sqlite3",
                         "--trusted-revocations-db", str(real))
    pending_wal_probe(data_dir)
    direct_backup_arm()
    product_revocation_probe()
    if control:
        start_report("D0 control: first start, trusted=not-upgraded", control / "rsia.sqlite3",
                     "--trusted-revocations-db", str(data))
    if restored:
        start_report("D1 first start, no trusted db", restored / "rsia.sqlite3")
        before = tree(upgraded)
        start_report("D2 first start, trusted=upgraded", restored / "rsia.sqlite3",
                     "--trusted-revocations-db", str(anchor))
        show(f"[D2]   upgraded directory diff={tree_diff(before, tree(upgraded))}")
finally:
    shutil.rmtree(BASE, ignore_errors=True)
PROBE_EOF
cat > "$TMP/table_change_probe.py" <<'PROBE_EOF'
import sys, unittest
sys.path.insert(0, sys.argv[1])
from scripts import test_restore_backup as t
CASES = [
    ("column added to root_budgets", "ALTER TABLE root_budgets ADD COLUMN synthetic_extra TEXT"),
    ("new empty table matching root_budget%", "CREATE TABLE root_budget_synthetic(id TEXT)"),
    ("column added to objects", "ALTER TABLE objects ADD COLUMN synthetic_extra TEXT"),
    ("column added to revoke_watermark", "ALTER TABLE revoke_watermark ADD COLUMN synthetic_extra TEXT"),
]
class X(unittest.TestCase):
    def test(self):
        for name, sql in CASES:
            s = t.Scenario(self, t.CURRENT); backup = s.backup(); anchor = s.anchor()
            t.add_synthetic_migration(anchor, 9)
            con = t.connect(anchor); con.execute(sql); con.close()
            _, r = s.restore(backup, anchor)
            print(f"{name}: exit={r.returncode} {r.stdout.strip()}{r.stderr.strip()}")
unittest.main(argv=["x"])
PROBE_EOF
cat > "$TMP/ns_probe.py" <<'PROBE_EOF'
import json, sys, unittest
sys.path.insert(0, sys.argv[1])
from scripts import test_restore_backup as t
class X(unittest.TestCase):
    def test(self):
        for ns in ("legacy-a", "namespace-not-in-backup"):
            s = t.Scenario(self, t.CURRENT); backup = s.backup(); anchor = s.anchor()
            t.add_synthetic_migration(anchor, 9)
            con = t.connect(anchor)
            con.execute("INSERT INTO objects(namespace,kind,id,owner,body) VALUES(?,'job','later','admin',?)",
                        (ns, json.dumps({"id": "later", "schema_version": "rsia.management_job.v2", "state": "succeeded"})))
            con.close()
            _, r = s.restore(backup, anchor)
            print(f"later management job in {ns}: exit={r.returncode} {r.stdout.strip()}{r.stderr.strip()}")
unittest.main(argv=["x"])
PROBE_EOF
cat > "$TMP/ddl_probe.py" <<'PROBE_EOF'
import sys, unittest, hashlib
sys.path.insert(0, sys.argv[1])
from scripts import test_restore_backup as t
restore = t.restore
ddl = open(sys.argv[2]).read()

class X(unittest.TestCase):
    def test(self):
        s = t.Scenario(self, t.CURRENT)
        backup = s.backup(); anchor = s.anchor()
        before = t.database_image(anchor)
        con = t.connect(anchor); con.executescript("BEGIN;\n" + ddl)
        con.execute("INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(9,'synthetic 9',1,?,-1)", (hashlib.sha384(ddl.encode()).digest(),))
        con.execute("COMMIT"); con.close()
        after = t.database_image(anchor)
        old_tables = before["tables"]
        old_tables = before["tables"]
        old_schema = {(a, b): d for a, b, c, d in before["schema"]}
        new_schema = {(a, b): d for a, b, c, d in after["schema"]}
        print("pre-existing table rows unchanged:", all(old_tables[n] == after["tables"].get(n) for n in old_tables))
        print("pre-existing schema objects unchanged:", all(old_schema[k] == new_schema.get(k) for k in old_schema))
        print("pre-existing tables gained only indexes among new objects attached to them:",
              all(a == "index" for a, b, c, d in after["schema"] if (a, b) not in old_schema and c in old_tables))
        dest, result = s.restore(backup, anchor)
        print("restore exit", result.returncode, result.stdout.strip(), result.stderr.strip())
unittest.main(argv=["x"])
PROBE_EOF
cat > "$TMP/budget_tables_probe.py" <<'PROBE_EOF'
import sys, unittest
from pathlib import Path
sys.path.insert(0, sys.argv[1])
from scripts import test_restore_backup as t
files = sys.argv[2:]
def shape(con):
    tables = [n for (n,) in con.execute("SELECT name FROM sqlite_master WHERE type='table' AND name LIKE 'root_budget%' ORDER BY name")]
    return {n: con.execute("SELECT cid,name,type,\"notnull\",dflt_value,pk FROM pragma_table_info(?)", (n,)).fetchall() for n in tables}
class X(unittest.TestCase):
    def test(self):
        s = t.Scenario(self, t.CURRENT)
        con = t.connect(s.history)
        before = shape(con)
        for i, f in enumerate(files):
            con.executescript("BEGIN;\n" + Path(f).read_text() + "\nCOMMIT;")
            after = shape(con)
            print(f"after DDL file {i+1}: root_budget tables before={len(before)} after={len(after)} "
                  f"new={sorted(set(after)-set(before))} column_changes={[n for n in before if before[n]!=after.get(n)]}")
        con.close()
unittest.main(argv=["x"])
PROBE_EOF
cat > "$TMP/target_probe.py" <<'PROBE_EOF'
"""An upgraded database (9th migration) as the thing being restored."""
import sys, unittest
sys.path.insert(0, sys.argv[1])
from scripts import test_restore_backup as t
restore = t.restore
class X(unittest.TestCase):
    def test(self):
        s = t.Scenario(self, t.CURRENT)
        anchor = s.anchor()
        t.add_synthetic_migration(anchor, 9)
        t.add_synthetic_migration(s.history, 9)
        cases = [("1a command line, backup of the upgraded database", s.backup("listed")),
                 ("1b command line, same backup with migration 9 removed from the manifest",
                  s.backup("hidden", manifest=lambda m: m["migrations"].pop()))]
        for index, (label, backup) in enumerate(cases):
            dest, r = s.restore(backup, anchor, f"restored-{index}")
            print(f"{label}: exit={r.returncode} stdout={r.stdout!r} stderr={r.stderr!r} dest exists={dest.exists()}")
        con = restore.readonly(anchor)
        try:
            restore.verify_db_schema(con, restore.current_migrations())
        except restore.IsolationError as error:
            print(f"2 direct call verify_db_schema: {type(error).__name__}: {error}")
        finally:
            con.close()
unittest.main(argv=["x"])
PROBE_EOF

mkdir "$TMP/evidence"
# log <evidence file> <ok|fail> <command line to record> <command...>
log() {
  local file=$TMP/evidence/$1 want=$2 label=$3 rc=0
  shift 3
  "$@" >"$TMP/step.out" 2>&1 || rc=$?
  cat "$TMP/step.out"
  {
    [ ! -s "$file" ] || echo
    echo "\$ $label"
    sed -E "/^ *(Compiling|Finished|Blocking|Downloaded|Downloading|Locking|Updating) /d
      s#$CARGO_TARGET_DIR#\$TARGET#g; s#$TREE#\$ROOT#g
      s#${DDL9:-/nonexistent-9}#0009.sql#g; s#${DDL10:-/nonexistent-10}#0010.sql#g; s#$TMP#\$TMP#g" "$TMP/step.out"
    echo "exit=$rc"
  } >>"$file"
  if [ "$want" = ok ] && [ "$rc" -ne 0 ]; then echo "failed: $label" >&2; exit 1; fi
  if [ "$want" = fail ]; then
    [ "$rc" -ne 0 ] || { echo "expected a failure: $label" >&2; exit 1; }
    echo "expected failure, exit=$rc"
  fi
}
expect() { grep -qF -- "$2" "$TMP/evidence/$1" || { echo "missing in $1: $2" >&2; exit 1; }; }
build() { # $1 = suffix: binary and test helper of the current tree
  cargo build --locked -p rsia
  cp "$CARGO_TARGET_DIR/debug/rsia" "$TMP/rsia-$1"
  exe=$(cargo test --locked -p evo-engine --test startup_gate_v42 --no-run 2>&1 |
    sed -n 's/.*(\(.*startup_gate_v42-[0-9a-f]*\))$/\1/p' | tail -1)
  cp "$exe" "$TMP/helper-$1"
}
e2e() { # <evidence file> <binary suffix> <what runs>
  log "$1" ok "python3.12 e2e.py \$ROOT rsia startup_gate_v42-test 0009.sql   # $3; probe as embedded in run.sh" \
    $PY "$TMP/e2e.py" "$TREE" "$TMP/rsia-$2" "$TMP/helper-$2" $DDL9
}
GATE="cargo test --locked -p evo-engine --test startup_gate_v42"
cd "$TREE"

echo "== before: baseline product code, new tests"
git apply "$HERE/repro.patch"
log 01-before-python.txt fail "python3.12 -m unittest scripts.test_restore_backup.AnchorSupersetTests   # baseline product code + repro.patch" \
  $PY -m unittest scripts.test_restore_backup.AnchorSupersetTests
log 02-before-rust-gate.txt fail "$GATE   # baseline product code + repro.patch" $GATE
log 09-a0a15-records.txt ok "python3.12 target_probe.py \$ROOT   # baseline restore script" $PY "$TMP/target_probe.py" "$TREE"
build baseline
e2e 03-e2e-before.txt baseline "baseline script, baseline rsia"

echo "== script change only"
git checkout -q -- .
git apply "$HERE/changes.patch"
git apply -R --include='crates/*/src/*' "$HERE/changes.patch"
e2e 04-e2e-script-only.txt baseline "patched script, baseline rsia"

echo "== all changes"
git checkout -q -- .
git apply "$HERE/changes.patch"
build patched
e2e 05-e2e-after.txt patched "patched script, patched rsia"
log 06-after-python.txt ok "python3.12 -m unittest scripts.test_restore_backup   # changes.patch" $PY -m unittest scripts.test_restore_backup
log 07-after-rust.txt ok "$GATE" $GATE
log 07-after-rust.txt ok "cargo test --locked -p evo-storage --test control_plane_facts" \
  cargo test --locked -p evo-storage --test control_plane_facts
log 07-after-rust.txt ok "cargo test --locked -p evo-engine --test management_backup_v45 -- restored_snapshot_running_backup_job_never_reexecutes" \
  cargo test --locked -p evo-engine --test management_backup_v45 -- restored_snapshot_running_backup_job_never_reexecutes

echo "== probes"
cd "$TMP"
log 08-schema-probes.txt ok "python3.12 table_change_probe.py \$ROOT   # later schema changes on the trusted database, patched script" \
  $PY table_change_probe.py "$TREE"
log 08-schema-probes.txt ok "python3.12 ns_probe.py \$ROOT   # later management job: namespace with vs. without a watermark in the backup" \
  $PY ns_probe.py "$TREE"
log 09-a0a15-records.txt ok "python3.12 target_probe.py \$ROOT   # patched restore script" $PY target_probe.py "$TREE"
if [ -n "$DDL9" ]; then
  log 08-schema-probes.txt ok "python3.12 ddl_probe.py \$ROOT 0009.sql   # draft 0009 DDL applied to the trusted database, patched script" \
    $PY ddl_probe.py "$TREE" "$DDL9"
  log 09-a0a15-records.txt ok "python3.12 budget_tables_probe.py \$ROOT 0009.sql 0010.sql" \
    $PY budget_tables_probe.py "$TREE" "$DDL9" $DDL10
fi

echo "== expected results"
expect 03-e2e-before.txt "[B1 backup.create backup, trusted=live directory, no upgrade] restore_backup.py exit=1"
expect 03-e2e-before.txt "[C2 offline backup, trusted=upgraded directory] restore_backup.py exit=1"
expect 04-e2e-script-only.txt "[C2 offline backup, trusted=upgraded directory] restore_backup.py exit=0"
expect 04-e2e-script-only.txt "[D2 first start, trusted=upgraded] rsia serve listening=False exit=1"
expect 04-e2e-script-only.txt "[F first start, trusted=upgraded] rsia serve listening=False exit=1"
expect 05-e2e-after.txt "[B1 backup.create backup, trusted=live directory, no upgrade] restore_backup.py exit=1"
expect 05-e2e-after.txt "[D2 first start, trusted=upgraded] rsia serve listening=True exit=None health_http=200"
expect 05-e2e-after.txt "[F] blobs in restored directory=1"
expect 05-e2e-after.txt "[F first start, trusted=upgraded] rsia serve listening=True exit=None health_http=200"
expect 05-e2e-after.txt "[F] watermarks after first revocation=[('default', 1)]"
expect 05-e2e-after.txt "[R1 trusted=live directory as the product left it] restore with 1 revocation event exit=1"
expect 05-e2e-after.txt "[R2 control: same database with the job object deleted] restore with 1 revocation event exit=0"
expect 05-e2e-after.txt "[W] before:"
for file in 02-before-rust-gate.txt 07-after-rust.txt; do
  # today's kernel behaviour, the same before and after the change
  expect $file "test current_limitation_a_job_in_a_namespace_without_any_watermark_row_is_admitted ... ok"
  expect $file "test a_new_level_zero_namespace_in_the_anchor_passes_the_script_but_not_the_gate ... ok"
  expect $file "test a_level_zero_row_only_in_the_backup_copy_is_refused_by_script_and_gate ... ok"
done
expect 07-after-rust.txt "test a_direct_backup_with_level_zero_watermark_restores_against_a_newer_anchor ... ok"
expect 08-schema-probes.txt "column added to root_budgets: exit=1"
expect 08-schema-probes.txt "later management job in namespace-not-in-backup: exit=0"
expect 09-a0a15-records.txt "1a command line, backup of the upgraded database: exit=1"
if [ -n "$DDL9" ]; then
  expect 05-e2e-after.txt "[H first start, trusted=upgraded with the given 0009 DDL] rsia serve listening=True"
  expect 09-a0a15-records.txt "new=[] column_changes=[]"
fi
[ -z "${EVIDENCE_OUT:-}" ] || cp "$TMP"/evidence/*.txt "$EVIDENCE_OUT"/
echo "ALL EXPECTED RESULTS REPRODUCED"
