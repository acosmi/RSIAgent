#!/usr/bin/env python3
"""Offline, anchored restore. Unknown schemas or stale accounting remain isolated."""
from __future__ import annotations
import argparse
import ctypes
from datetime import datetime, timezone
from decimal import Decimal, InvalidOperation
import hashlib
import json
import math
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import sqlite3
import stat
import sys
import time
import uuid

BACKUP_SCHEMA = "rsia.backup.v2"
DELTA_SCHEMA = "rsia.revoke_delta.v1"
KNOWN_MIGRATIONS = [1, 2, 4, 5, 6, 7, 8]
# A backup may stop at a strict prefix of KNOWN_MIGRATIONS only once it holds the
# root budget ledger: protected_facts compares the root_budget% tables 0005 creates.
ROOT_BUDGET_MIGRATION = 5
MIGRATIONS_RECORD_SCHEMA = "rsia.restore_migrations.v1"

class IsolationError(Exception):
    pass

def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise IsolationError("duplicate JSON object key")
        result[key] = value
    return result

def reject_nonstandard_number(value):
    raise IsolationError(f"non-finite JSON number: {value}")

def finite_json(value):
    if isinstance(value,float) and not math.isfinite(value):
        raise IsolationError("non-finite JSON number")
    if isinstance(value,dict):
        for item in value.values(): finite_json(item)
    elif isinstance(value,list):
        for item in value: finite_json(item)
    return value

def read_json(raw):
    return finite_json(json.loads(raw, object_pairs_hook=unique_object,
        parse_constant=reject_nonstandard_number))

def host_decimal_parts(token):
    # Match reviewed_decimal's order without Decimal's host exponent range:
    # grammar, i64 exponent, checked fraction subtraction, zero, trailing zeros.
    parsed=re.fullmatch(r"(-?)(0|[1-9][0-9]*)(?:\.([0-9]+))?(?:[eE]([+-]?)([0-9]+))?",token)
    if parsed is None: raise IsolationError("invalid current host raw JSON")
    negative,whole,fraction,exponent_sign,exponent_digits=parsed.groups()
    digits=(exponent_digits or "0").lstrip("0") or "0"
    limit="9223372036854775808" if exponent_sign=="-" else "9223372036854775807"
    if len(digits)>len(limit) or (len(digits)==len(limit) and digits>limit):
        raise IsolationError("invalid current host raw JSON")
    # Only at most 19 significant exponent digits reach int(), even if the
    # original legal exponent has many leading zeros.
    exponent=int(digits)*(-1 if exponent_sign=="-" else 1)
    fraction=fraction or ""
    exponent-=len(fraction)
    if not -(1<<63)<=exponent<=(1<<63)-1:
        raise IsolationError("invalid current host raw JSON")
    coefficient=(whole+fraction).lstrip("0")
    if not coefficient: return (False,"0",0)
    trimmed=coefficient.rstrip("0")
    exponent+=len(coefficient)-len(trimmed)
    if not -(1<<63)<=exponent<=(1<<63)-1:
        raise IsolationError("invalid current host raw JSON")
    return (negative=="-",trimmed,exponent)

HOST_POW10=tuple(float(10**exponent) for exponent in range(309))

def read_host_json_tokens(raw):
    """Bounded raw numeric/key gate, also applied to embedded source UTF-8."""
    if not isinstance(raw,str) or len(raw.encode("utf-8"))>262144:
        raise IsolationError("invalid current host raw JSON")
    def decimal_token(token):
        try:
            exact=host_decimal_parts(token)
            # The validated original digits follow serde_json's default
            # u64 accumulator, then binary64 cast and decimal scaling. Keeping
            # fractional trailing zeros here matters before the precision gate.
            mantissa,_,explicit_digits=token.removeprefix("-").lower().partition("e")
            whole,_,fraction=mantissa.partition(".")
            significand=0;exponent=0
            for offset,character in enumerate(whole):
                updated=significand*10+ord(character)-ord("0")
                if updated>(1<<64)-1:
                    exponent=len(whole)-offset
                    break
                significand=updated
            for character in fraction:
                updated=significand*10+ord(character)-ord("0")
                if updated>(1<<64)-1: break
                significand=updated;exponent-=1
            explicit=0;exponent_overflow=False
            negative_exponent=explicit_digits.startswith("-")
            for character in explicit_digits.lstrip("+-"):
                explicit=explicit*10+ord(character)-ord("0")
                if explicit>(1<<31)-1:
                    exponent_overflow=True
                    break
            if exponent_overflow:
                if significand and not negative_exponent:
                    raise IsolationError("invalid current host raw JSON")
                rounded=0.0
            else:
                exponent=max(-(1<<31),min((1<<31)-1,
                    exponent+(-explicit if negative_exponent else explicit)))
                rounded=float(significand)
                while True:
                    if -308<=exponent<=308:
                        rounded=rounded*HOST_POW10[exponent] if exponent>=0 else rounded/HOST_POW10[-exponent]
                        break
                    if rounded==0.0: break
                    if exponent>=0:
                        raise IsolationError("invalid current host raw JSON")
                    rounded/=HOST_POW10[308];exponent+=308
            if token.startswith("-"): rounded=-rounded
            if not math.isfinite(rounded) or host_decimal_parts(host_json_wire(rounded))!=exact:
                raise IsolationError("invalid current host raw JSON")
            return rounded
        except (InvalidOperation,ValueError,OverflowError) as error:
            raise IsolationError("invalid current host raw JSON") from error
    def integer_token(token):
        # serde_json keeps i64/u64, but negative zero and integer overflow
        # become Float. The same exact decimal roundtrip gate still applies.
        digits=token.removeprefix("-")
        limit="9223372036854775808" if token.startswith("-") else "18446744073709551615"
        bounded=len(digits)<len(limit) or (len(digits)==len(limit) and digits<=limit)
        return int(token) if bounded and token!="-0" else decimal_token(token)
    try:
        value=json.loads(raw,object_pairs_hook=unique_object,parse_float=decimal_token,
            parse_int=integer_token,parse_constant=reject_nonstandard_number)
    except (ValueError,RecursionError) as error:
        raise IsolationError("invalid current host raw JSON") from error
    nodes=0
    stack=[(value,0)]
    while stack:
        item,depth=stack.pop()
        nodes+=1
        if nodes>32768:
            raise IsolationError("invalid current host raw JSON")
        if isinstance(item,(dict,list)):
            if depth>=256:
                raise IsolationError("invalid current host raw JSON")
            children=item.values() if isinstance(item,dict) else item
            stack.extend((part,depth+1) for part in children)
    # Precision and resource checks above see the actual tokens before the
    # ordinary protected-facts representation receives any binary floats.
    return value

HOST_SOURCE_FIELDS=("schema_version","source_kind","source_schema","extractor_version","original_utf8")
HOST_DECLARATION_FIELDS=("name","value_type","enum_values","default")
HOST_ITEM_FIELDS=("name","coverage","mapped_field","consumer","reason","renamed_from","test_ref","capability","value_type","enum_values","default")
HOST_MANIFEST_FIELDS=("schema_version","host","host_version","adapter_version","source_kind","source_schema","extractor_version","source_envelope_digest","source_digest","items","retired")
HOST_DIFF_FIELDS=("added","removed","renamed","type_changed","enum_changed","default_changed","mapping_changed","legacy_untyped")

def host_json_wire(value):
    # serde_json's finite number spelling for the registered typed wire. This
    # does not replace any legacy canonicalization or protected-facts algorithm.
    if isinstance(value,float):
        if not math.isfinite(value): raise IsolationError("non-finite current host number")
        spelling=repr(value)
        if "e" in spelling:
            mantissa,exponent=spelling.split("e")
            exponent=int(exponent)
            if -5<=exponent<16:
                spelling=format(Decimal(spelling),"f")
                if "." not in spelling: spelling+=".0"
            else: spelling=mantissa.removesuffix(".0")+"e"+format(exponent,"+d")
        return spelling
    if isinstance(value,dict):
        return "{"+",".join(json.dumps(k,ensure_ascii=False)+":"+host_json_wire(v) for k,v in value.items())+"}"
    if isinstance(value,list): return "["+",".join(map(host_json_wire,value))+"]"
    return json.dumps(value,ensure_ascii=False,separators=(",",":"),allow_nan=False)

def host_digest(value):
    return hashlib.sha256(host_json_wire(value).encode("utf-8")).hexdigest()

def host_ordered(value,fields):
    exact_object(value,fields,"current host DTO")
    return {key:value[key] for key in fields}

def host_number_comparison(value):
    # ReviewedDecimal's coefficient/exponent form, without Decimal.normalize's
    # context-dependent rounding. This is value/budget data, never digest wire.
    sign,digits,exponent=Decimal(host_json_wire(value)).as_tuple()
    coefficient="".join(map(str,digits)).lstrip("0")
    if not coefficient: return "0"
    trimmed=coefficient.rstrip("0")
    exponent+=len(coefficient)-len(trimmed)
    return ("-" if sign else "")+trimmed+("e"+str(exponent) if exponent else "")

def host_default_size(value):
    size=0;pending=[value]
    while pending:
        part=pending.pop()
        if isinstance(part,dict):
            size+=2+max(0,len(part)-1)
            size+=sum(len(json.dumps(key,ensure_ascii=False).encode("utf-8"))+1 for key in part)
            pending.extend(part.values())
        elif isinstance(part,list):
            size+=2+max(0,len(part)-1);pending.extend(part)
        elif type(part) in (int,float): size+=len(host_number_comparison(part))
        else: size+=len(json.dumps(part,ensure_ascii=False,separators=(",",":"),allow_nan=False).encode("utf-8"))
        if size>4096: raise IsolationError("invalid current host default size")
    return size

def host_same_value(left,right):
    # Mirrors ReviewedSemanticValueV1, rather than bool/int Python equality or
    # serde Number's integer/float variant equality. Object order is irrelevant.
    pending=[(left,right)]
    while pending:
        a,b=pending.pop()
        if type(a) in (int,float) and type(b) in (int,float):
            if host_number_comparison(a)!=host_number_comparison(b): return False
        elif type(a) is not type(b): return False
        elif isinstance(a,dict):
            if set(a)!=set(b): return False
            pending.extend((a[key],b[key]) for key in a)
        elif isinstance(a,list):
            if len(a)!=len(b): return False
            pending.extend(zip(a,b))
        elif a!=b: return False
    return True

def host_default(value,kind,choices):
    if not isinstance(value,dict) or value.get("kind") not in ("none","unknown","value"):
        raise IsolationError("invalid current host default")
    tag=value["kind"]
    exact_object(value,("kind","value") if tag=="value" else ("kind",),"current host default")
    if tag!="value": return {"kind":tag}
    raw=value["value"]
    valid={"bool":lambda:type(raw) is bool,"integer":lambda:type(raw) is int and -(1<<63)<=raw<=(1<<64)-1,
        "string":lambda:isinstance(raw,str),"enum":lambda:isinstance(raw,str) and raw in choices,
        "string_list":lambda:isinstance(raw,list) and all(isinstance(x,str) for x in raw),
        "object":lambda:isinstance(raw,dict),"opaque":lambda:False}
    if kind not in valid or not valid[kind](): raise IsolationError("invalid current host default type")
    host_default_size(raw)
    def sorted_value(v):
        if isinstance(v,dict): return {k:sorted_value(v[k]) for k in sorted(v)}
        if isinstance(v,list): return [sorted_value(x) for x in v]
        return v
    return {"kind":tag,"value":sorted_value(raw)}

def host_identifier(value):
    if not isinstance(value,str) or not 1<=len(value)<=128 or any(not(c.isascii() and (c.isalnum() or c in "-_.:")) for c in value):
        raise IsolationError("invalid current host identifier")

HOST_RUST_WHITE_SPACE="\u0009\u000a\u000b\u000c\u000d\u0020\u0085\u00a0\u1680\u2000\u2001\u2002\u2003\u2004\u2005\u2006\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000"

def host_nonempty_text(value):
    # Rust trim uses Unicode White_Space, excluding Python's C0 separators.
    if not isinstance(value,str) or not any(character not in HOST_RUST_WHITE_SPACE for character in value):
        raise IsolationError("invalid current host text")

def host_text(value,limit):
    host_nonempty_text(value)
    if len(value.encode("utf-8"))>limit or "\u0000" in value:
        raise IsolationError("invalid current host text")

def host_declaration(raw):
    declaration=host_ordered(raw,HOST_DECLARATION_FIELDS)
    host_identifier(declaration["name"])
    ty=declaration["value_type"];choices=declaration["enum_values"]
    if ty not in ("bool","integer","string","enum","string_list","object","opaque") or not isinstance(choices,list) or not all(isinstance(x,str) for x in choices):
        raise IsolationError("invalid current host declarations")
    if (ty=="enum" and (not choices or choices!=sorted(set(choices)))) or (ty!="enum" and choices):
        raise IsolationError("invalid current host enum")
    declaration["default"]=host_default(declaration["default"],ty,choices)
    return declaration

def validate_current_host_content(value,namespace,kind,identity):
    host_ordered(value,("id","schema_version","manifest","manifest_digest","source","extracted","extracted_typed","predecessor_surface_id","upgrade_diff"))
    host_identifier(namespace);host_identifier(value["id"])
    if kind!="artifact" or value["id"]!=identity or value["schema_version"]!="rsia.host_surface_record.v2":
        raise IsolationError("current host physical identity differs")
    previous=value["predecessor_surface_id"]
    if previous is not None:
        host_identifier(previous)
        if previous==identity: raise IsolationError("current host predecessor is itself")
    source=host_ordered(value["source"],HOST_SOURCE_FIELDS)
    if tuple(source[k] for k in HOST_SOURCE_FIELDS[:-1])!=("rsia.host_source_envelope.v1","reviewed_fixture","rsia.host_reviewed_declarations.v1","rsia.host_reviewed_declarations.extractor.v1"):
        raise IsolationError("invalid current host source envelope")
    original=read_host_json_tokens(source["original_utf8"])
    host_ordered(original,("schema_version","host","host_version","declarations"))
    host_identifier(original["host"]);host_text(original["host_version"],128)
    if original["schema_version"]!=source["source_schema"] or not isinstance(original["declarations"],list) or not original["declarations"]:
        raise IsolationError("invalid current host declarations")
    declarations=[];names=[]
    for raw in original["declarations"]:
        declaration=host_declaration(raw);name=declaration["name"]
        if name in names:
            raise IsolationError("invalid current host declarations")
        names.append(name);declarations.append(declaration)
    if not isinstance(value["extracted_typed"],list): raise IsolationError("invalid current host typed extraction")
    typed=[host_declaration(raw) for raw in value["extracted_typed"]]
    if not host_same_value(value["extracted"],names) or not host_same_value(typed,declarations):
        raise IsolationError("current host extraction differs from original")
    manifest=host_ordered(value["manifest"],HOST_MANIFEST_FIELDS)
    if (manifest["schema_version"]!="rsia.host_surface.v2" or manifest["host"]!=original["host"] or manifest["host_version"]!=original["host_version"]
        or any(manifest[k]!=source[k] for k in ("source_kind","source_schema","extractor_version"))
        or manifest["source_envelope_digest"]!=host_digest(source)
        or manifest["source_digest"]!=hashlib.sha256(source["original_utf8"].encode("utf-8")).hexdigest()):
        raise IsolationError("current host source identity differs")
    host_text(manifest["adapter_version"],128)
    if not isinstance(manifest["items"],list) or len(manifest["items"])!=len(declarations): raise IsolationError("current host item coverage differs")
    consumers={**{f"skill.{x}":"compiler" for x in ("content","applicability","counterexample","required_capabilities","dependencies")},
        **{f"improver.{x}":"worker" for x in ("instruction","max_candidates","max_rounds")},
        **{f"improver.exploration_policy.{x}":"exploration.decide_elastic" for x in ("significant_gain_micros","stagnation_abs_gain_micros","stagnation_window","max_focus_actions","fairness_wait_rounds")},
        "host.model":"runner","host.tools":"runner"}
    mapped=set();items=[]
    for raw,declaration in zip(manifest["items"],declarations):
        item=host_ordered(raw,HOST_ITEM_FIELDS);host_text(item["reason"],512)
        if any(item[k] is not None and not isinstance(item[k],str) for k in ("mapped_field","consumer","renamed_from","test_ref","capability")):
            raise IsolationError("invalid current host optional field")
        item_declaration=host_declaration({key:item[key] for key in HOST_DECLARATION_FIELDS})
        item["default"]=item_declaration["default"]
        if not host_same_value(item_declaration,declaration): raise IsolationError("current host typed item differs")
        if item["renamed_from"] is not None:host_identifier(item["renamed_from"])
        if item["coverage"]=="supported":
            field=item["mapped_field"]
            if field not in consumers or field in mapped or item["consumer"]!=consumers[field] or item["value_type"]=="opaque" or item["default"]["kind"]=="unknown":
                raise IsolationError("invalid current host supported mapping")
            host_nonempty_text(item["test_ref"]);host_identifier(item["capability"]);mapped.add(field)
        elif item["coverage"] not in ("runtime_owned","unsupported") or item["mapped_field"] is not None:
            raise IsolationError("invalid current host classification")
        items.append(item)
    if not isinstance(manifest["retired"],list): raise IsolationError("invalid current host retired declarations")
    retired=[];retired_names=set()
    for raw in manifest["retired"]:
        item=host_ordered(raw,("name","reason"));host_identifier(item["name"]);host_text(item["reason"],512)
        if item["name"] in names or item["name"] in retired_names:raise IsolationError("invalid current host retired declaration")
        retired.append(item);retired_names.add(item["name"])
    manifest["items"]=items;manifest["retired"]=retired
    if value["manifest_digest"]!=host_digest(manifest):raise IsolationError("current host manifest digest differs")
    diff=host_ordered(value["upgrade_diff"],HOST_DIFF_FIELDS)
    for key,values in diff.items():
        if not isinstance(values,list):raise IsolationError("invalid current host upgrade diff")
        if key=="renamed":
            for entry in values:
                host_ordered(entry,("from","to"));host_identifier(entry["from"]);host_identifier(entry["to"])
        else:
            for entry in values:host_identifier(entry)
    if previous is None and (retired or any(item["renamed_from"] is not None for item in items)
        or diff!={key:sorted(names) if key=="added" else [] for key in HOST_DIFF_FIELDS}):
        raise IsolationError("current host upgrade diff differs")

def read_current_host_raw(raw,namespace,kind,identity):
    try:
        value=read_host_json_tokens(raw)
        validate_current_host_content(value,namespace,kind,identity)
        return value
    except (IsolationError,ValueError,TypeError,KeyError,RecursionError,OverflowError) as error:
        raise IsolationError("invalid current host raw JSON") from error

def exact_object(value,keys,name):
    if not isinstance(value,dict) or set(value)!=set(keys):
        raise IsolationError(f"invalid {name} fields")

def exact_int(value,name,minimum=0):
    if type(value) is not int or value<minimum:
        raise IsolationError(f"invalid {name}")
    return value

def exact_string(value,name,allow_empty=False):
    if not isinstance(value,str) or (not allow_empty and not value):
        raise IsolationError(f"invalid {name}")
    return value

def exact_hex(value,length,name):
    exact_string(value,name)
    if len(value)!=length or any(c not in "0123456789abcdef" for c in value):
        raise IsolationError(f"invalid {name}")
    return value

def verify_file_entry(entry,name):
    exact_object(entry,("path","sha256","bytes"),name)
    exact_string(entry["path"],f"{name} path")
    exact_hex(entry["sha256"],64,f"{name} sha256")
    exact_int(entry["bytes"],f"{name} bytes")

def verify_migration_entry(entry):
    exact_object(entry,("version","description","checksum_hex","success"),"migration")
    exact_int(entry["version"],"migration version",1)
    exact_string(entry["description"],"migration description")
    exact_hex(entry["checksum_hex"],96,"migration checksum")
    if entry["success"] is not True:
        raise IsolationError("migration is not successful")

def verify_watermark_entry(entry):
    exact_object(entry,("namespace","seq","digest"),"watermark")
    exact_string(entry["namespace"],"watermark namespace")
    exact_int(entry["seq"],"watermark seq")
    exact_hex(entry["digest"],64,"watermark digest")

def verify_delta_event(event):
    exact_object(event,("seq","previous_digest","digest","source_kind","source_id",
        "tombstone_digest","reason","created_at"),"delta event")
    exact_int(event["seq"],"delta event seq",1)
    exact_hex(event["previous_digest"],64,"delta previous digest")
    exact_hex(event["digest"],64,"delta digest")
    if event["source_kind"] not in ("run","artifact"): raise IsolationError("unsupported delta source kind")
    exact_string(event["source_id"],"delta source id")
    exact_hex(event["tombstone_digest"],64,"tombstone digest")
    exact_string(event["reason"],"delta reason")
    exact_int(event["created_at"],"delta created_at")

def load_json(path):
    raw = path.read_bytes()
    value = read_json(raw)
    if not isinstance(value, dict):
        raise IsolationError("JSON document must be an object")
    return value, raw

def reject_path_links(path):
    absolute=Path(path)
    if not absolute.is_absolute(): absolute=Path.cwd()/absolute
    # Keep .. until its preceding component has been checked for a link.
    current=Path(absolute.anchor)
    for part in absolute.parts[1:]:
        current=current/part
        if stat.S_ISLNK(current.lstat().st_mode):
            raise IsolationError("symlink in supplied path ancestry")

def regular(path):
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
        raise IsolationError(f"linked or non-regular member: {path.name}")
    return info

def private_metadata(info):
    if info.st_uid != os.geteuid() or stat.S_IMODE(info.st_mode) & 0o077:
        raise IsolationError("data_directory_insecure")

def restore_ancestors(path):
    reject_path_links(path)
    for parent in Path(path).resolve(strict=True).parents:
        info=parent.lstat()
        sticky_root=info.st_uid==0 and info.st_mode & stat.S_ISVTX
        if not stat.S_ISDIR(info.st_mode) or info.st_uid not in (0,os.geteuid()) or (info.st_mode & 0o022 and not sticky_root):
            raise IsolationError("data_directory_insecure")

def safe_member(root, relative):
    reject_path_links(root)
    if not isinstance(relative, str) or not relative or "\\" in relative:
        raise IsolationError("invalid member path")
    pure = PurePosixPath(relative)
    if pure.is_absolute() or any(p in ("", ".", "..") for p in relative.split("/")) or str(pure) != relative:
        raise IsolationError("noncanonical member path")
    path = root
    root_info=root.lstat()
    if not stat.S_ISDIR(root_info.st_mode):
        raise IsolationError("backup root is not a real directory")
    private_metadata(root_info)
    for index, part in enumerate(pure.parts):
        path = path / part
        info = path.lstat()
        if index < len(pure.parts)-1:
            if not stat.S_ISDIR(info.st_mode):
                raise IsolationError("linked or non-directory member ancestor")
        else:
            regular(path)
        private_metadata(info)
    return path

def open_member(root, relative):
    safe_member(root,relative)
    parts=PurePosixPath(relative).parts
    fd=os.open(root,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW)
    try:
        for part in parts[:-1]:
            child=os.open(part,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW,dir_fd=fd)
            os.close(fd);fd=child
        return os.open(parts[-1],os.O_RDONLY|os.O_NOFOLLOW,dir_fd=fd)
    finally:
        os.close(fd)

def sha256_file(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()

def readonly(path):
    reject_path_links(path)
    regular(path)
    con = sqlite3.connect(path.resolve().as_uri()+"?mode=ro", uri=True)
    con.execute("PRAGMA query_only=ON")
    return con

def sqlx_description(file_name):
    # sqlx-core 0.8.6 migrate/source.rs resolve_blocking, which sqlx::migrate! also uses:
    # split once at "_", strip the type suffix with trim_end_matches, then "_" -> " ".
    rest = file_name.split("_",1)[1]
    suffix = ".up.sql" if rest.endswith(".up.sql") else ".down.sql" if rest.endswith(".down.sql") else ".sql"
    while rest.endswith(suffix):
        rest = rest[:-len(suffix)]
    return rest.replace("_"," ")

def code_migrations():
    """version -> (sqlx description, file bytes, SHA-384 hex): each file read once."""
    folder = Path(__file__).resolve().parents[1]/"crates/evo-storage/migrations"
    found = {}
    for path in folder.glob("*.sql"):
        version = int(path.name.split("_",1)[0])
        if version in found:
            raise IsolationError("duplicate code migration")
        raw = path.read_bytes()
        found[version] = (sqlx_description(path.name), raw, hashlib.sha384(raw).hexdigest())
    if sorted(found) != KNOWN_MIGRATIONS:
        raise IsolationError("unsupported current migration set")
    return found

def current_migrations():
    return {version: checksum for version,(_,_,checksum) in code_migrations().items()}

def verify_db_schema(con, expected, *, revocation_source=False):
    """Strict by default: exactly `expected`. Only the trusted revocation source, which is
    read and never restored, may also hold further migrations, each with an integer version above
    every expected one."""
    rows = con.execute("SELECT version,checksum,success FROM _sqlx_migrations ORDER BY version").fetchall()
    found = {v: bytes(c).hex() for v,c,ok in rows if ok==1}
    if revocation_source:
        newest = max(expected)
        differs = (any(found.get(version)!=checksum for version,checksum in expected.items())
            or any(type(version) is not int or version<newest for version in set(found)-set(expected)))
    else:
        differs = found != expected
    if differs or len(rows)!=len(found):
        raise IsolationError("database migration checksums differ from current code")
    if con.execute("PRAGMA integrity_check").fetchone() != ("ok",):
        raise IsolationError("database integrity failed")

def missing_migrations(versions):
    """The versions a backup on `versions` lacks, in order; [] for the current set.

    Only the current set or a strict prefix of it that already holds the root
    budget ledger (0005) is restorable. A gap, an unknown or future version and an
    older prefix stay isolated."""
    if not versions or versions != KNOWN_MIGRATIONS[:len(versions)]:
        raise IsolationError("unsupported manifest migrations: not a prefix of the current migration set")
    if versions[-1] < ROOT_BUDGET_MIGRATION:
        raise IsolationError("backup predates the root budget ledger (0005); protected facts cannot be verified")
    return KNOWN_MIGRATIONS[len(versions):]

def verify_backup_migrations(con, versions, expected):
    """The backup database holds exactly the manifest's ledger, every row successful
    with the current file's checksum, and passes the integrity check."""
    rows = con.execute("SELECT version,success FROM _sqlx_migrations ORDER BY version").fetchall()
    if [version for version,_ in rows] != versions:
        raise IsolationError("backup database migrations differ from its manifest")
    if any(success!=1 for _,success in rows):
        raise IsolationError("backup database has an unsuccessful migration")
    verify_db_schema(con,{version: expected[version] for version in versions})

def verify_manifest(backup):
    manifest, raw = load_json(safe_member(backup,"backup-manifest.json"))
    exact_object(manifest,("schema_version","complete","database","blobs","migrations",
        "watermarks","created_at"),"backup manifest")
    if manifest.get("schema_version")!=BACKUP_SCHEMA or manifest.get("complete") is not True:
        raise IsolationError("incomplete or unsupported backup")
    exact_int(manifest["created_at"],"backup created_at")
    verify_file_entry(manifest["database"],"database entry")
    if not isinstance(manifest["blobs"],list) or not isinstance(manifest["migrations"],list) or not isinstance(manifest["watermarks"],list):
        raise IsolationError("manifest collections must be arrays")
    for entry in manifest["blobs"]: verify_file_entry(entry,"blob entry")
    for entry in manifest["migrations"]: verify_migration_entry(entry)
    for entry in manifest["watermarks"]: verify_watermark_entry(entry)
    expected = current_migrations()
    migrations = manifest.get("migrations",[])
    versions = [m["version"] for m in migrations]
    # The current set, or a strict prefix the restore upgrades before publication.
    missing_migrations(versions)
    if any(m.get("success") is not True or m.get("checksum_hex")!=expected[m["version"]] for m in migrations):
        raise IsolationError("manifest migration checksums differ from current code")
    entries = [manifest["database"], *manifest["blobs"]]
    if entries[0].get("path")!="rsia.sqlite3":
        raise IsolationError("invalid database member")
    seen = {"backup-manifest.json"}
    for index,entry in enumerate(entries):
        relative = entry["path"]
        path = safe_member(backup,relative)
        if relative in seen or (index and (len(PurePosixPath(relative).parts)!=3 or not relative.startswith("blobs/"))):
            raise IsolationError("duplicate or invalid backup member")
        seen.add(relative)
        if regular(path).st_size != entry["bytes"] or sha256_file(path)!=entry["sha256"]:
            raise IsolationError("member bytes or digest mismatch")
        if index and path.name != entry["sha256"]:
            raise IsolationError("blob filename differs from content digest")
    # Reject unlisted files and every linked directory, rather than copying a tree.
    allowed_dirs = {str(parent) for name in seen for parent in PurePosixPath(name).parents if str(parent)!="."}
    for directory, dirs, files in os.walk(backup,followlinks=False):
        for name in dirs:
            p=Path(directory)/name
            if not stat.S_ISDIR(p.lstat().st_mode) or p.relative_to(backup).as_posix() not in allowed_dirs:
                raise IsolationError("linked or unlisted backup directory")
        for name in files:
            p=Path(directory)/name
            regular(p)
            if p.relative_to(backup).as_posix() not in seen:
                raise IsolationError("unlisted backup file")
    watermarks={}
    for row in manifest["watermarks"]:
        ns,seq,digest=row["namespace"],row["seq"],row["digest"]
        if ns in watermarks:
            raise IsolationError("invalid backup watermark")
        watermarks[ns]=(seq,digest)
    if not watermarks:
        raise IsolationError("missing backup watermark")
    with readonly(backup/"rsia.sqlite3") as con:
        verify_backup_migrations(con,versions,expected)
        if dict((n,(s,d)) for n,s,d in con.execute("SELECT namespace,seq,digest FROM revoke_watermark")) != watermarks:
            raise IsolationError("manifest/database watermark mismatch")
    return manifest,raw,watermarks

def protected_facts(con,namespaces):
    # Conservative restore: later consumption requires a new backup; never reset a ledger.
    # The schema list below is mirrored by evo-storage lifecycle.rs (PROTECTED_SCHEMA_VERSIONS
    # plus PROTECTED_ACTION_SCHEMA_VERSIONS); the tests assert that the two stay equal.
    facts=[]
    for ns,kind,id,body,current_host in con.execute("""
        SELECT namespace,kind,id,body,
          CASE WHEN json_valid(body) THEN EXISTS (
            SELECT 1 FROM json_each(objects.body) member
            WHERE member.key='schema_version' AND member.type='text'
              AND member.value='rsia.host_surface_record.v2'
          ) ELSE 0 END
        FROM objects ORDER BY namespace,kind,id"""):
        if ns not in namespaces:
            continue
        value=read_current_host_raw(body,ns,kind,id) if current_host else read_json(body)
        schema=value.get("schema_version","")
        trace_redacted = schema == "rsia.redacted.v1" and value.get("original_schema") == "rsia.trace_export.v1"
        if trace_redacted:
            if (set(value) != {"id", "schema_version", "state", "original_kind", "original_schema", "original_digest", "metadata"}
                    or kind != "artifact" or value.get("id") != id
                    or value.get("state") != "source_revoked" or value.get("original_kind") != "artifact"
                    or not isinstance(value.get("metadata"), dict)
                    or not isinstance(value.get("original_digest"), str)
                    or len(value["original_digest"]) != 64
                    or any(char not in "0123456789abcdef" for char in value["original_digest"])):
                raise IsolationError("trace export redaction shape differs")
        if kind in ("budget","reservation","evaluation","receipt") or schema in (
            "rsia.typed_artifact_envelope.v1","rsia.exploration_artifact_envelope.v1",
            "rsia.optimization.stage_fact.v1","rsia.budget_call_ref.v1",
            "rsia.budget_call_e16_ref.v1",
            "rsia.e16.export_attempt.v1","rsia.e16.delivery_audit.v1",
            "rsia.e16.export_attempt.v2","rsia.e16.delivery_audit.v2",
            "rsia.optimization.stage_fact.v2",
            "rsia.monitoring.consolidation_claim.v1","rsia.monitoring.consolidation_run.v1",
            "rsia.monitoring.consolidation_staging.v1","rsia.monitoring.consolidation_proposal.v1",
            "rsia.monitoring.environment_drift.v1",
            "rsia.practice_registration.v1","rsia.practice_registration_binding.v1",
            "rsia.practice_attempt_set.v1","rsia.curriculum_artifact_envelope.v1",
            "rsia.management_job.v1","rsia.replay_economic_artifact_envelope.v1",
            "rsia.monitoring.consolidation_proposal.v2",
            "rsia.management_job.v2", "rsia.trace_export.v1","rsia.practice_attempt_set.v2") or trace_redacted:
            facts.append((ns,kind,id,value))
    # Monetary state and irreversible dispatch counters must also agree.
    tables=[r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type='table' AND name LIKE 'root_budget%'")]
    # 0008 adds the three root_budget_stage_plan% tables. A consistent backup on a
    # strict 0005-0007 prefix legitimately has no such tables yet; treat their
    # absence there as the same empty facts the upgraded anchor has. Once the DB
    # records 0008, a missing table is a real difference and is not padded.
    try:
        has_stage_plan=con.execute("SELECT 1 FROM _sqlx_migrations WHERE version=8").fetchone() is not None
    except sqlite3.OperationalError:
        # Synthetic protection-shape tests have no migration ledger.
        has_stage_plan=True
    table_facts=[]
    if tables and not has_stage_plan:
        for table in ("root_budget_stage_plan_bindings","root_budget_stage_plan_controls","root_budget_stage_plan_calls"):
            if table not in tables:
                table_facts.append((table,[]))
    for table in sorted(tables):
        rows=con.execute('SELECT * FROM "'+table+'"').fetchall()
        table_facts.append((table,sorted(rows,key=repr)))
    facts.extend(sorted(table_facts,key=lambda entry:entry[0]))
    return facts

def verify_delta(path,manifest_raw,base,anchor,backup,database=None):
    if anchor is None:
        raise IsolationError("--trusted-revocations-db is required")
    anchor=Path(anchor)
    if anchor.resolve().is_relative_to(backup.resolve()) or os.path.samefile(anchor,backup/"rsia.sqlite3") or (anchor.parent/"backup-manifest.json").exists():
        raise IsolationError("revocation anchor must be independent of backup")
    delta,_=load_json(path)
    exact_object(delta,("schema_version","base_manifest_sha256","namespaces"),"revoke delta")
    exact_hex(delta["base_manifest_sha256"],64,"delta base manifest digest")
    if delta.get("schema_version")!=DELTA_SCHEMA or delta.get("base_manifest_sha256")!=hashlib.sha256(manifest_raw).hexdigest():
        raise IsolationError("delta schema or backup binding differs")
    entries=delta.get("namespaces",[])
    if not isinstance(entries,list): raise IsolationError("delta namespaces must be an array")
    for entry in entries:
        exact_object(entry,("namespace","base_seq","base_digest","events","latest_seq","latest_digest"),"delta namespace")
        exact_string(entry["namespace"],"delta namespace id")
        exact_int(entry["base_seq"],"delta base seq")
        exact_hex(entry["base_digest"],64,"delta base digest")
        exact_int(entry["latest_seq"],"delta latest seq")
        exact_hex(entry["latest_digest"],64,"delta latest digest")
        if not isinstance(entry["events"],list): raise IsolationError("delta events must be an array")
        for event in entry["events"]: verify_delta_event(event)
    if len(entries)!=len(base) or {e.get("namespace") for e in entries}!=set(base):
        raise IsolationError("delta namespaces differ")
    replay=[]
    latest_watermarks={}
    anchored_tombstones=[]
    with readonly(anchor) as trusted, readonly(database or backup/"rsia.sqlite3") as old:
        trusted.execute("BEGIN")
        verify_db_schema(trusted,current_migrations(),revocation_source=True)
        accounting=protected_facts(trusted,base)
        if accounting!=protected_facts(old,base):
            raise IsolationError("consumed query/alpha/dispatch/accounting facts changed; make a fresh backup")
        for entry in entries:
            ns=entry["namespace"]; seq,digest=base[ns]
            latest=trusted.execute("SELECT seq,digest FROM revoke_watermark WHERE namespace=?",(ns,)).fetchone()
            if latest is None or latest[0]<seq or (latest[0]==seq and latest[1]!=digest):
                raise IsolationError("missing or stale trusted revocation anchor")
            if (entry.get("base_seq"),entry.get("base_digest"))!=(seq,digest) or (entry.get("latest_seq"),entry.get("latest_digest"))!=latest:
                raise IsolationError("delta does not reach trusted latest watermark")
            latest_watermarks[ns]={"seq":latest[0],"digest":latest[1]}
            authoritative=[]
            for id,raw in trusted.execute("SELECT id,body FROM objects WHERE namespace=? AND kind='tombstone'",(ns,)):
                t=read_json(raw)
                required={"id","schema_version","source_kind","reason","watermark_seq","watermark_digest","created_at"}
                if set(t)!=required or t["schema_version"]!="rsia.revoke_tombstone.v1" or t["id"]!=id or t["source_kind"] not in ("run","artifact"):
                    raise IsolationError("unknown trusted tombstone schema")
                anchored_tombstones.append((ns,id,t))
                if t["watermark_seq"]<=seq:
                    row=old.execute("SELECT body FROM objects WHERE namespace=? AND kind='tombstone' AND id=?",(ns,id)).fetchone()
                    if row is None or read_json(row[0])!=t:
                        raise IsolationError("backup omits an already consumed revocation")
                else:
                    authoritative.append((t,hashlib.sha256(raw.encode()).hexdigest()))
            authoritative.sort(key=lambda pair:pair[0]["watermark_seq"])
            expected=[];previous=digest
            for t,td in authoritative:
                expected.append({"seq":t["watermark_seq"],"previous_digest":previous,"digest":t["watermark_digest"],"source_kind":t["source_kind"],"source_id":t["id"],"tombstone_digest":td,"reason":t["reason"],"created_at":t["created_at"]})
                previous=t["watermark_digest"]
            if [e["seq"] for e in expected]!=list(range(seq+1,latest[0]+1)) or previous!=latest[1] or entry.get("events")!=expected:
                raise IsolationError("delta is incomplete or differs from trusted revocation events")
            replay.extend({"namespace":ns,**event} for event in expected)
    snapshot={"watermarks":latest_watermarks,"tombstones":sorted(anchored_tombstones,key=lambda row:(row[0],row[1])),"accounting":accounting}
    snapshot_bytes=json.dumps(snapshot,sort_keys=True,separators=(",",":"),default=lambda v:bytes(v).hex()).encode()
    return replay,{"path_local_only":str(anchor.resolve()),"watermarks":latest_watermarks,
        "control_plane_digest":hashlib.sha256(snapshot_bytes).hexdigest(),
        "verified_at":datetime.now(timezone.utc).isoformat(),
        "scope":"Operator designates this SQLite path as the current trusted control plane. Verification covers backup namespaces, all anchored revocations and non-rewound consumed facts at this observed snapshot. It cannot authenticate a stale copy falsely designated as current; administrator switching remains separate."}

def replay_delta(database,events):
    with sqlite3.connect(database) as con:
        con.execute("BEGIN IMMEDIATE")
        for e in events:
            body={"id":e["source_id"],"schema_version":"rsia.revoke_tombstone.v1","source_kind":e["source_kind"],"reason":e["reason"],"watermark_seq":e["seq"],"watermark_digest":e["digest"],"created_at":e["created_at"]}
            con.execute("INSERT INTO objects(namespace,kind,id,owner,body) VALUES(?,'tombstone',?,'restore',?) ON CONFLICT(namespace,kind,id) DO UPDATE SET body=excluded.body,revision=objects.revision+1",(e["namespace"],e["source_id"],json.dumps(body)))
            con.execute("UPDATE revoke_watermark SET seq=?,digest=? WHERE namespace=?",(e["seq"],e["digest"],e["namespace"]))
            identity=json.dumps([e["namespace"],e["source_kind"],e["source_id"],e["seq"],e["digest"]],ensure_ascii=False,separators=(",",":")).encode()
            job_id="revoke-"+hashlib.sha256(identity).hexdigest()[:32]
            con.execute("INSERT INTO revoke_cleanup_jobs(namespace,job_id,source_kind,source_id,watermark_seq,watermark_digest,state,created_at,updated_at) VALUES(?,?,?,?,?,?,'pending',?,?)",(e["namespace"],job_id,e["source_kind"],e["source_id"],e["seq"],e["digest"],e["created_at"],e["created_at"]))
            for kind in ("__budget_scan","__world_scan",e["source_kind"]):
                con.execute("INSERT INTO revoke_cleanup_frontier(namespace,job_id,node_kind,node_id) VALUES(?,?,?,?)",(e["namespace"],job_id,kind,e["source_id"]))
            con.execute("INSERT INTO revoke_cleanup_events(namespace,job_id,node_kind,node_id,event_kind,event_at,details) VALUES(?,?,?,?,?,?,?)",(e["namespace"],job_id,e["source_kind"],e["source_id"],"logical_block_restored",e["created_at"],json.dumps({"watermark_seq":e["seq"],"watermark_digest":e["digest"]})))

def apply_missing_migrations(database,versions):
    """Upgrade the private restore copy from a strict prefix to the current migration set.

    Does what sqlx 0.8.6 does when Store::open runs sqlx::migrate! (Migrator::run_direct,
    SqliteConnection::apply), with foreign keys ON as Store::open connects: in version
    order, one transaction per migration runs the file's SQL and inserts its ledger row
    (version, description derived from the file name, success TRUE, checksum = SHA-384
    of the file bytes, execution_time -1); after the commit execution_time becomes the
    elapsed nanoseconds. The upgraded copy must then pass the full-set check again.
    Returns [{"version","checksum_sha384"}] of the applied migrations."""
    missing=missing_migrations(versions)
    if not missing:
        return []
    code=code_migrations()
    applied=[]
    con=sqlite3.connect(database,isolation_level=None)
    try:
        con.execute("PRAGMA foreign_keys=ON")
        for version in missing:
            description,raw,checksum=code[version]
            sql=raw.decode("utf-8")
            started=time.perf_counter_ns()
            try:
                # executescript() hands each statement to SQLite's own parser, as sqlx does.
                # It would commit a transaction that is already open, so BEGIN goes first.
                con.executescript("BEGIN IMMEDIATE;\n"+sql)
                if not con.in_transaction:
                    raise IsolationError(f"migration {version} ended its own transaction")
                con.execute("INSERT INTO _sqlx_migrations ( version, description, success, checksum, execution_time ) VALUES ( ?, ?, TRUE, ?, -1 )",(version,description,bytes.fromhex(checksum)))
                con.execute("COMMIT")
            except BaseException:
                if con.in_transaction:
                    try: con.execute("ROLLBACK")
                    except sqlite3.Error: pass
                raise
            elapsed=time.perf_counter_ns()-started
            con.execute("UPDATE _sqlx_migrations SET execution_time = ? WHERE version = ?",(elapsed,version))
            applied.append({"version":version,"checksum_sha384":checksum})
    finally:
        con.close()
    check=readonly(database)
    try:
        verify_db_schema(check,{version: entry[2] for version,entry in code.items()})
    finally:
        check.close()
    return applied

def publish_exclusive(source,dest):
    libc=ctypes.CDLL(None,use_errno=True)
    if sys.platform=="darwin":
        result=libc.renamex_np(os.fsencode(source),os.fsencode(dest),4)
    elif sys.platform.startswith("linux") and hasattr(libc,"renameat2"):
        result=libc.renameat2(-100,os.fsencode(source),-100,os.fsencode(dest),1)
    else:
        raise IsolationError("atomic no-overwrite directory publication unavailable")
    if result:
        raise OSError(ctypes.get_errno(),"exclusive directory publication failed")

def main():
    if sys.platform not in ("darwin","linux"):
        print("ISOLATE unsupported; not mounting",file=sys.stderr);return 1
    parser=argparse.ArgumentParser()
    for name in ("backup","dest","revoke-delta"):
        parser.add_argument("--"+name,required=True)
    parser.add_argument("--trusted-revocations-db")
    args=parser.parse_args();backup=Path(args.backup);dest=Path(args.dest)
    if os.path.lexists(dest):
        print("dest exists; refusing overwrite",file=sys.stderr);return 2
    temp=dest.parent/f".{dest.name}.restore-{uuid.uuid4().hex}"
    try:
        restore_ancestors(dest.parent)
        parent_info=dest.parent.lstat()
        if not stat.S_ISDIR(parent_info.st_mode) or parent_info.st_uid not in (0,os.geteuid()) or parent_info.st_mode & 0o022:
            raise IsolationError("data_directory_insecure")
        restore_ancestors(backup)
        if args.trusted_revocations_db is not None:
            anchor=Path(args.trusted_revocations_db)
            restore_ancestors(anchor)
            private_metadata(regular(anchor))
            for suffix in ("-wal","-shm"):
                member=Path(str(anchor)+suffix)
                if os.path.lexists(member):
                    info=member.lstat()
                    if not stat.S_ISREG(info.st_mode):
                        raise IsolationError("data_directory_insecure")
                    private_metadata(info)
        manifest,raw,base=verify_manifest(backup)
        events,anchor_receipt=verify_delta(Path(args.revoke_delta),raw,base,args.trusted_revocations_db,backup)
        temp.mkdir(mode=0o700)
        for entry in [manifest["database"],*manifest["blobs"]]:
            source=safe_member(backup,entry["path"]);target=temp/entry["path"]
            directory=temp
            for part in PurePosixPath(entry["path"]).parts[:-1]:
                directory=directory/part
                if not directory.exists(): directory.mkdir(mode=0o700)
            # Open final component with O_NOFOLLOW and verify the copied bytes again.
            fd=open_member(backup,entry["path"])
            with os.fdopen(fd,"rb") as reader, os.fdopen(os.open(target,os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600),"wb") as writer:
                info=os.fstat(reader.fileno())
                if not stat.S_ISREG(info.st_mode) or info.st_nlink!=1:
                    raise IsolationError("member changed during copy")
                shutil.copyfileobj(reader,writer);writer.flush();os.fsync(writer.fileno())
            if target.stat().st_size!=entry["bytes"] or sha256_file(target)!=entry["sha256"]:
                raise IsolationError("copied member digest differs")
        # A backup on a strict migration prefix is upgraded here, inside the private copy,
        # before the anchor comparison, the delta replay and publication (plan §11).
        source_versions=[m["version"] for m in manifest["migrations"]]
        applied=apply_missing_migrations(temp/"rsia.sqlite3",source_versions)
        # Re-read the independent anchor immediately before applying/publishing.
        latest_events,latest_anchor=verify_delta(Path(args.revoke_delta),raw,base,args.trusted_revocations_db,backup,temp/"rsia.sqlite3")
        if events!=latest_events or anchor_receipt["control_plane_digest"]!=latest_anchor["control_plane_digest"]:
            raise IsolationError("trusted anchor changed during restore")
        anchor_receipt=latest_anchor
        replay_delta(temp/"rsia.sqlite3",events)
        with os.fdopen(os.open(temp/"restore.json",os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600),"w") as receipt:
            receipt.write(json.dumps({"schema_version":"rsia.restore_receipt.v2","backup_manifest_sha256":hashlib.sha256(raw).hexdigest(),"replayed_revoke_events":len(events),"isolated":False,"trusted_anchor":anchor_receipt,"receipt_scope":"local_only_not_for_export"})+"\n")
            receipt.flush();os.fsync(receipt.fileno())
        if applied:
            # Operator-facing side record; restore.json and the startup gate are unchanged.
            with os.fdopen(os.open(temp/"restore.migrations.json",os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600),"w") as record:
                record.write(json.dumps({"schema":MIGRATIONS_RECORD_SCHEMA,"source_versions":source_versions,"applied":applied,"current_versions":KNOWN_MIGRATIONS})+"\n")
                record.flush();os.fsync(record.fileno())
        for directory,_,_ in os.walk(temp,topdown=False):
            directory_fd=os.open(directory,os.O_RDONLY|os.O_DIRECTORY)
            try: os.fsync(directory_fd)
            finally: os.close(directory_fd)
        publish_exclusive(temp,dest)
    except (IsolationError,OSError,sqlite3.Error,ValueError,KeyError,TypeError) as error:
        shutil.rmtree(temp,ignore_errors=True)
        print(f"ISOLATE {error}; not mounting",file=sys.stderr);return 1
    print(f"RESTORE_OK events={len(events)} migrations_applied={','.join(str(m['version']) for m in applied) or 'none'}");return 0

if __name__=="__main__":
    os.umask(0o077)
    raise SystemExit(main())
