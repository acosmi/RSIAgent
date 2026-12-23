---
name: install-rsiagent
description: End-to-end installation, configuration, verification, and safe daily usage of RSIAgent (rsia-v1.0-kernel) over stdio MCP or authenticated local HTTP, strictly enforcing locked builds, 0700 data-directory permissions, single-writer lock discipline, and honest Stage A-0a boundaries. Use whenever a user wants to install, configure, connect, test, or uninstall RSIAgent from this single URL.
---

# Install & Run RSIAgent (`rsia-v1.0-kernel`)

> **One-URL Canonical Skill**: `https://raw.githubusercontent.com/openwrok/RSIAgent/main/skills/install-rsiagent/SKILL.md`  
> **Target Release Tag**: `rsia-v1.0-kernel` (`97d4c050f0537155b3e6c55b1736b23a7fc17a01`)  
> **License**: `source_available_personal_noncommercial_free` — Source-Available (Non-Commercial); see root `LICENSE`. Personal learning, academic research, educational use, benchmarking, and internal non-commercial evaluation are free; commercial production or revenue-generating use requires prior written authorization from Acosmi.  
> **Honest Scope Declarations**:
> - `guarantee_tier`: `default_local_single_tenant` (no enterprise multi-tenant guarantees)
> - `host_claims`: `none (reference_host_structural_only)` (no certified live external host claims yet; Stage A-0b is separate)
> - `review_independence`: `ci_isolated_single_author`
> - `effect`: `not_claimed` (no empirical paid-model recursion gain claimed; Gate 0 / `E14–E15` are separate)
> - `bank_epoch_id`: `null` (Phase-1 frozen SQLite migrations `0001..0008`; no Phase-2 `0009` dynamic memory)

---

## Non-Negotiable Safety Rules (Follow Strictly)

1. **Supported OS only**: **Linux or macOS** (POSIX local permission gates and `umask(0o077)` return `LocalPermissionError::Unsupported` on other operating systems).
2. **Never skip `--locked`**: Always build from the immutable `rsia-v1.0-kernel` tag using `cargo build --release --locked -p rsia` and exact Rust toolchain `1.98.1` (`rust-toolchain.toml`).
3. **Never pass a bare filename `--data rsia.sqlite3`**: A bare filename resolves the data directory to `.` (current working directory), requiring the working directory itself to be mode `0700` and placing `.rsia.lock` there. Always create a dedicated `0700` symlink-free directory and pass an **expanded absolute path**.
4. **Never weaken fail-closed checks or leak secrets**:
   - Never pass tokens as positional CLI arguments, in shell history/rc files, in client JSON for `rsia mcp`, or in browser storage.
   - `rsia mcp` does **not** use authentication tokens; never pass `RSIA_*_TOKEN` or positional secrets to `rsia mcp`.
   - `rsia manage` and `rsia review` read authentication exclusively from the `RSIA_MANAGEMENT_TOKEN` environment variable (never via CLI flags).
   - All configured `rsia serve` role tokens must be `16..=4096` bytes, free of control characters, and **mutually distinct** (duplicate tokens fail closed at startup).
5. **Single-writer lock (`.rsia.lock`)**: Never run `rsia mcp` and `rsia serve` against the same `--data` directory at the same time — the second process fails closed with `data directory is already locked by another RSIA process`.
6. **Never auto-delete user data**: Uninstalling must remove only the installed binary and source clone; never delete `~/.local/share/rsiagent` without explicit user confirmation.

---

## Step 1 — Preflight Checks

Ask or verify the user's environment before running commands:

```bash
uname -s                                    # Must be Darwin (macOS) or Linux
git --version
rustup --version
cc --version || clang --version             # Native C linker (Xcode CLT on macOS / build-essential on Linux)
python3 --version                           # Optional: used for local JSON/MCP smoke check
curl --version                              # Optional: used for Mode B health check
df -h ~                                     # Ensure >= 3 GiB free for release build
```

Install the exact pinned Rust toolchain (`1.98.1`, matching `rust-toolchain.toml`) if not already present:

```bash
# Default (global):
rustup toolchain install 1.98.1 --profile minimal --component rustfmt --component clippy

# Mainland China mirror option (optional; keeps exact version 1.98.1):
RUSTUP_DIST_SERVER="https://rsproxy.cn" \
RUSTUP_UPDATE_ROOT="https://rsproxy.cn/rustup" \
  rustup toolchain install 1.98.1 --profile minimal --component rustfmt --component clippy
```

---

## Step 2 — Clone Immutable Tag, Build `--locked`, and Install Binary

Clone into a dedicated source directory (default `~/src/RSIAgent`; ask the user if they prefer another path), detach at immutable tag **`rsia-v1.0-kernel`**, verify the exact commit SHA **`97d4c050f0537155b3e6c55b1736b23a7fc17a01`**, compile `rsia`, and install to `~/.local/bin/rsia`:

```bash
install -d -m 0755 "$HOME/src"
# Set RSIA_REPO_URL to an approved mirror (e.g. your acosmi.com mirror) if GitHub is slow/unreachable:
RSIA_REPO_URL="${RSIA_REPO_URL:-https://github.com/openwrok/RSIAgent.git}"
git clone "$RSIA_REPO_URL" "$HOME/src/RSIAgent"
cd "$HOME/src/RSIAgent"
git checkout --detach rsia-v1.0-kernel
test "$(git rev-parse HEAD)" = "97d4c050f0537155b3e6c55b1736b23a7fc17a01"

# Default (global):
cargo build --release --locked -p rsia

# Mainland China Cargo sparse mirror option (optional; touches no global Cargo config and enforces Cargo.lock SHA-256):
# cargo \
#   --config 'source.crates-io.replace-with="rsproxy-sparse"' \
#   --config 'source.rsproxy-sparse.registry="sparse+https://rsproxy.cn/index/"' \
#   build --release --locked -p rsia

install -d -m 0755 "$HOME/.local/bin"
install -m 0755 target/release/rsia "$HOME/.local/bin/rsia"
```

Verify the installed binary works and `~/.local/bin` is reachable (if not in `PATH`, use the full path `$HOME/.local/bin/rsia` or let the user add `~/.local/bin` to their shell profile):

```bash
"$HOME/.local/bin/rsia" --version
"$HOME/.local/bin/rsia" --help
```

*(Optional disk cleanup after installing the binary: `rm -rf "$HOME/src/RSIAgent/target"` frees build artifacts while keeping `~/.local/bin/rsia` intact.)*

---

## Step 3 — Create the Private Data Directory (`0700`)

RSIAgent enforces strict POSIX ownership and permission invariants on the data directory and database files:
- Data directory must be owned by the current `euid`, mode `0700` (`mode & 0o077 == 0`), and **not** a symlink.
- Ancestor directories on the real path must be owned by `root` (`0`) or the current `euid` and must not be group/world-writable unless protected by the sticky bit (`0o1000`).
- Database files (`.sqlite3`, `-wal`, `-shm`) and `.rsia.lock` must remain mode `0600` with link count `nlink == 1` (no hard links).

Create the private data directory and print the expanded absolute paths (needed verbatim for MCP client configs):

```bash
install -d -m 0700 "$HOME/.local/share/rsiagent"
printf 'RSIA_BIN=%s\nRSIA_DB=%s\n' \
  "$HOME/.local/bin/rsia" \
  "$HOME/.local/share/rsiagent/rsia.sqlite3"
```

> **Restored backups only**: `--trusted-revocations-db <PATH>` is only accepted when admitting a restored backup directory and requires zero symlinks along its full path. Omit it for fresh installations.

---

## Step 4 — Choose Operating Mode

Ask the user which mode they want to set up first (both modes can share the same database **sequentially**, never simultaneously):

- **Mode A — Stdio MCP (Recommended for daily host use, \$0 external API cost)**: Connect an AI coding agent (Antigravity, Claude Code, Cursor, Codex, OpenCode) directly over stdio MCP (`rsia mcp`). The host uses **its own model quota** to run tasks and submit structured feedback/proposals; RSIAgent itself makes zero external model calls.
- **Mode B — Local HTTP Daemon + Review/Manage Governance (`rsia serve`)**: Run the authenticated local HTTP API (`127.0.0.1:7788`) for `GET /healthz`, `GET /v1/health`, `/v1/tools/*`, `/v1/host/*`, `/v1/manage/*`, plus CLI governance via `rsia review` and `rsia manage`.

---

### Mode A: Stdio MCP Setup & Handshake Verification

#### A.1 Verify Real Stdio Handshake (Before Editing Host Config)

`rsia mcp` speaks strict `\n`-delimited NDJSON JSON-RPC on stdout (max frame `65536` bytes, rejects duplicate JSON keys) and writes its startup posture line to stderr:
`rsia startup: code_execution=disabled sandbox=unavailable recovery=normal`

Run a self-contained 3-message handshake smoke test (closes stdin on EOF so `rsia mcp` drains cleanly and exits `0`):

```bash
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"install-verify","version":"1.0.0"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}' \
| "$HOME/.local/bin/rsia" mcp \
    --data "$HOME/.local/share/rsiagent/rsia.sqlite3" \
    --namespace default \
    --actor stdio-agent
```

Confirm:
1. Exit code is `0`.
2. `stderr` shows `rsia startup: code_execution=disabled sandbox=unavailable recovery=normal`.
3. `id: 1` returns `serverInfo: {"name":"rsia","version":"0.2.0"}`.
4. `id: 2` lists **exactly 4 tools**: `evo_prepare`, `evo_feedback`, `evo_propose`, `evo_inspect` (zero management/admin tools exposed).

#### A.2 Configure Your Host MCP Client

Replace `/ABSOLUTE/HOME` with the real expanded path printed in Step 3 (do **not** rely on `$HOME` expansion inside JSON configs, and do **not** attach any `RSIA_*_TOKEN` environment variables):

```json
{
  "mcpServers": {
    "rsiagent": {
      "command": "/ABSOLUTE/HOME/.local/bin/rsia",
      "args": [
        "mcp",
        "--data", "/ABSOLUTE/HOME/.local/share/rsiagent/rsia.sqlite3",
        "--namespace", "default",
        "--actor", "stdio-agent"
      ]
    }
  }
}
```

- **Antigravity / Cursor / Claude Desktop / OpenCode**: Merge the `rsiagent` entry under `mcpServers` in the host's MCP configuration file (change `--actor` to identify your host if desired, e.g. `"antigravity"`).
- **Claude Code CLI**:
  ```bash
  claude mcp add rsiagent -- \
    "$HOME/.local/bin/rsia" mcp \
    --data "$HOME/.local/share/rsiagent/rsia.sqlite3" \
    --namespace default \
    --actor claude-code
  ```
- **Codex CLI**: Add a matching `[mcp_servers.rsiagent]` stdio entry in `~/.codex/config.toml` using the exact expanded `command` and `args` above.

> **Important**: `rsia mcp` is strictly local **stdio** (`transport-io`); `rsia serve` exposes the authenticated local HTTP JSON API (`/v1/*`, `/healthz`, `/v1/health`) only.

---

### Mode B: Authenticated Local HTTP Service + `rsia review` / `rsia manage`

> **Single-Writer Lock Rule**: Before starting `rsia serve` on `~/.local/share/rsiagent/rsia.sqlite3`, stop/disconnect any `rsia mcp` client using that same data directory so `.rsia.lock` is released.

#### B.1 Role-Separated Token Environment Variables

`rsia serve` reads up to **4 distinct role tokens** from the environment (each `16..=4096` bytes, no control characters, and **all configured tokens must differ from one another** or startup fails closed with `duplicate auth token`):

| Env Var (for `rsia serve`) | Granted Role | Typical Routes |
| --- | --- | --- |
| `RSIA_HTTP_TOKEN` | `Role::Agent` | `/v1/health`, `/v1/tools/{prepare,feedback,propose,inspect}` |
| `RSIA_HOST_TOKEN` | `Role::Host` | `/v1/health`, `/v1/host/*` |
| `RSIA_ADMIN_TOKEN` | `Role::Admin` | `/v1/health`, `/v1/manage/*`, `rsia review` |
| `RSIA_EVALUATOR_TOKEN` | `Role::Evaluator` | `/v1/health`, evaluation endpoints |

If **no** token env vars are set, `rsia serve` still starts fail-closed: loopback `GET /healthz` returns `200 {"status":"ok"}`, while `/v1/health` and all `/v1/*` sensitive routes return `503 {"error":{"code":"authentication_not_configured"}}`.

Generate ephemeral session tokens in memory (do **not** commit them or save plaintext tokens in shell rc files):

```bash
export RSIA_HTTP_TOKEN="$(openssl rand -hex 24)"
export RSIA_HOST_TOKEN="$(openssl rand -hex 24)"
export RSIA_ADMIN_TOKEN="$(openssl rand -hex 24)"
export RSIA_EVALUATOR_TOKEN="$(openssl rand -hex 24)"
```

#### B.2 Start `rsia serve` and Verify Health Endpoints

Start the local loopback daemon (Terminal 1):

```bash
"$HOME/.local/bin/rsia" serve \
  --bind 127.0.0.1:7788 \
  --data "$HOME/.local/share/rsiagent/rsia.sqlite3" \
  --namespace default \
  --actor http-agent \
  --evaluator-actor evaluator
```

Verify both health endpoints from another terminal (Terminal 2):

```bash
# 1. Unauthenticated zero-side-effect loopback liveness probe
curl -fsS http://127.0.0.1:7788/healthz
# Expected: {"status":"ok"}

# 2. Authenticated zero-write status endpoint (Agent | Host | Admin | Evaluator)
curl -fsS -H "Authorization: Bearer $RSIA_ADMIN_TOKEN" http://127.0.0.1:7788/v1/health
```

Confirm `/v1/health` reports:
- `guarantee_tier`: `"default_local_single_tenant"`
- `capability_level`: `"ToolOnly"`
- `host_claims`: `"none (reference_host_structural_only)"`
- `bank_epoch_id`: `null`
- `schema_digests`: the exact 7 frozen migrations (`0001, 0002, 0004, 0005, 0006, 0007, 0008`)

Graceful shutdown: send `Ctrl-C` (`SIGINT`) or `SIGTERM` — during drain, `/healthz` returns `503 {"error":{"code":"shutting_down"}}` and `.rsia.lock` is released cleanly.

#### B.3 Review & Manage CLI (`RSIA_MANAGEMENT_TOKEN` Only)

`rsia review` and `rsia manage` read authentication exclusively from the `RSIA_MANAGEMENT_TOKEN` environment variable (`16..=4096` bytes, no control chars; never via CLI flags).

- `rsia review` enforces `Role::Admin` on the server (and restricts `--url` to loopback/localhost/private addresses), and admin management operations (`backup.create`, `budget.root.authorize`, `budget.stage_plan.bind`, `budget.calls.list_open`, `budget.call.reconcile`) also require `Role::Admin`. Run them with `RSIA_MANAGEMENT_TOKEN="$RSIA_ADMIN_TOKEN"`:

```bash
# Inspect a stored candidate, stage fact, or formal report (read-only)
RSIA_MANAGEMENT_TOKEN="$RSIA_ADMIN_TOKEN" \
  "$HOME/.local/bin/rsia" review \
    --kind typed_candidate \
    --id "<OBJECT_ID>" \
    --detail metadata \
    --url http://127.0.0.1:7788

# Submit or inspect a management job
RSIA_MANAGEMENT_TOKEN="$RSIA_ADMIN_TOKEN" \
  "$HOME/.local/bin/rsia" manage <operation> \
    --url http://127.0.0.1:7788 \
    --request-file /path/to/request.json
# Or query an existing job:
RSIA_MANAGEMENT_TOKEN="$RSIA_ADMIN_TOKEN" \
  "$HOME/.local/bin/rsia" manage <operation> \
    --url http://127.0.0.1:7788 \
    --job-id "<JOB_ID>"
```

---

## Step 5 — Coexistence Workflows & Daily \$0-External-API Loop

### Single-Writer Coexistence (Pick One Pattern)

1. **MCP-First + Periodic HTTP Governance**: Keep your host attached to `rsia mcp` during coding. When you want to run `rsia review` or `rsia manage`, disconnect/pause the MCP host to release `.rsia.lock` → start `rsia serve` → run `review`/`manage` → stop `rsia serve` with `SIGINT`/`SIGTERM` → reconnect MCP.
2. **Always-On HTTP Daemon**: Run `rsia serve` continuously; connect agents over HTTP `/v1/tools/*` (with `RSIA_HTTP_TOKEN`) and run `rsia review` / `rsia manage` concurrently (with `RSIA_MANAGEMENT_TOKEN="$RSIA_ADMIN_TOKEN"`). Do **not** launch `rsia mcp` on the same `--data` directory while `rsia serve` is running.

### Running the \$0-External-API Controlled Evolution Loop

Because `rsia` bootstraps with `model_id = "disabled"` and `CapabilityLevel::ToolOnly`, it incurs **zero external LLM API charges**. Your host agent drives the online loop using its own model quota:

1. **`evo_prepare`**: Pass `{request_key, goal, capabilities}` → receive a version-locked active skill snapshot and `run_id`.
2. **Execute task**: Your host completes the task normally without evolution blocking.
3. **`evo_feedback`**: Record `{request_key, run_id, outcome, details, failure_class}`.
4. **`evo_propose`**: When a reusable lesson/fix emerges, the host drafts and submits a bounded candidate (`{request_key, run_id, kind, parent_snapshot, hypothesis, applicability, counterexample, content, evidence_refs, required_capabilities, dependencies}`). Proposals **never self-approve**.
5. **`evo_inspect`**: Read authorized redacted objects (`{kind, id}`) in the caller's fixed scope.
6. **Independent Governance (`Admin` / `Evaluator`)**: Inspect candidates via `rsia review` and manage lifecycle transitions via `rsia manage` before any candidate becomes `Active`.

> **Known Phase-1 Boundaries**:
> - `development.probe_compose.{enable,disable}` (`HS01`) is **OFF by default** and requires explicit opt-in via management operations.
> - `repair_template.register` and `direction_hint.register` intentionally return `400 management_operation_not_wired` in `rsia-v1.0-kernel`.
> - `/v1/manage/release.rollback` intentionally returns `400 management_operation_plane_mismatch` (formal authority plane).
> - Dynamic memory (`0009`, `PrepareV2`, `/v1/host/memory/*`) is Phase-2 (`rsia-v2.0-memory`, gated on Gate 0) and is **not** present in `rsia-v1.0-kernel`.

---

## Step 6 — Safe Uninstall & Cleanup

1. Stop any running `rsia serve` (`SIGINT`/`SIGTERM`) and remove the `rsiagent` entry from your MCP client config so no process holds `.rsia.lock`.
2. Remove only the installed binary and source clone:
   ```bash
   rm -f "$HOME/.local/bin/rsia"
   rm -rf "$HOME/src/RSIAgent"
   ```
3. **Preserve user data by default**: Do **not** remove `$HOME/.local/share/rsiagent` automatically. Only delete it if the user explicitly confirms they want all local RSIAgent databases, audit history, and candidates erased:
   ```bash
   # ONLY after explicit user confirmation:
   rm -rf "$HOME/.local/share/rsiagent"
   ```
