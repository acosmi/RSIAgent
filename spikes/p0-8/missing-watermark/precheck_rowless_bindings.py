#!/usr/bin/env python3
"""usage: precheck_rowless_bindings.py [--compare] <database or directory>...

Read-only check for a database that is about to get its level-0 watermark rows.
In every namespace without a watermark row it looks at object bodies and
idempotency responses for two shapes whose watermark is null:

  compiler input binding    has binding_digest and profile_registration_id
  formal authority record   has closure_roots and issued_by

Schema names are not consulted, so an unknown schema of either shape is listed
too. Exit code 1 if anything is listed.

--compare also reports rows that hold any null "...watermark..." key, in any
table, that neither shape catches."""
import json
import os
import sqlite3
import sys

SHAPES = (("binding_digest", "profile_registration_id"), ("closure_roots", "issued_by"))


def values(node):
    """Every object nested in node, including JSON carried inside a string."""
    if isinstance(node, dict):
        yield node
        for child in node.values():
            yield from values(child)
    elif isinstance(node, list):
        for child in node:
            yield from values(child)
    elif isinstance(node, str) and node[:1] in "{[" and "watermark" in node:
        try:
            yield from values(json.loads(node))
        except ValueError:
            return


def narrow(document):
    return any(
        "watermark" in item
        and item["watermark"] is None
        and any(all(key in item for key in shape) for shape in SHAPES)
        for item in values(document)
    )


def broad(document):
    return any(
        "watermark" in key and value is None
        for item in values(document)
        for key, value in item.items()
    )


def parse(text):
    if isinstance(text, bytes):
        text = text.decode("utf-8", "replace")
    if not isinstance(text, str) or "watermark" not in text:
        return None
    try:
        return json.loads(text)
    except ValueError:
        return None


def check(path, compare):
    con = sqlite3.connect(f"file:{path}?mode=ro", uri=True, timeout=1)
    tables = [r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type='table'")]
    if "revoke_watermark" not in tables or "objects" not in tables:
        return [], []
    born = {r[0] for r in con.execute("SELECT namespace FROM revoke_watermark")}
    hits, keys = [], set()
    for table, column, kind in (("objects", "body", "kind"), ("idempotency", "response", None)):
        names = [r[1] for r in con.execute(f"PRAGMA table_info({table})")]
        for row in con.execute(f"SELECT rowid, * FROM {table}"):
            record = dict(zip(["rowid"] + names, row))
            if record["namespace"] in born:
                continue
            document = parse(record[column])
            if document is None or not narrow(document):
                continue
            keys.add((table, record["rowid"]))
            schema = document.get("schema_version") if isinstance(document, dict) else None
            identity = record.get("id") or record.get("key") or f"rowid {record['rowid']}"
            hits.append((record["namespace"], record[kind] if kind else table, identity, schema))
    missed = []
    if compare:
        for table in tables:
            if "fts" in table:
                continue
            names = [r[1] for r in con.execute(f'PRAGMA table_info("{table}")')]
            for row in con.execute(f'SELECT rowid, * FROM "{table}"'):
                record = dict(zip(["rowid"] + names, row))
                if (table, record["rowid"]) in keys:
                    continue
                for column in names:
                    document = parse(record[column])
                    if document is not None and broad(document):
                        missed.append((table, column, record.get("namespace"), record.get("id")))
    con.close()
    return hits, missed


def databases(root):
    if os.path.isfile(root):
        yield root
    for base, _, files in os.walk(root):
        for name in sorted(files):
            yield os.path.join(base, name)


def main(argv):
    compare = "--compare" in argv
    roots = [a for a in argv if a != "--compare"]
    if not roots:
        print(__doc__, file=sys.stderr)
        return 2
    seen = unreadable = 0
    hits, missed = [], []
    for root in roots:
        for path in databases(root):
            try:
                with open(path, "rb") as handle:
                    if handle.read(16) != b"SQLite format 3\x00":
                        continue
                found, other = check(path, compare)
            except (OSError, sqlite3.Error):
                unreadable += 1
                continue
            seen += 1
            hits += found
            missed += other
    for namespace, kind, identity, schema in hits:
        print(f"namespace={namespace} kind={kind} id={identity} schema={schema}")
    for table, column, namespace, identity in missed:
        print(f"not caught by the two shapes: {table}.{column} namespace={namespace} id={identity}")
    summary = f"databases={seen} unreadable={unreadable} listed={len(hits)}"
    if compare:
        summary += f" not_caught={len(missed)}"
    print(summary)
    return 1 if hits or unreadable else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
