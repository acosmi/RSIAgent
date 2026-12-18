<p align="center">
  <img src="docs/assets/rsia-banner.jpg" alt="RSIAgent" width="100%">
</p>

<h1 align="center">RSIAgent</h1>

<p align="center">
  <b>Kontrollierte rekursive Selbstverbesserungs-Laufzeitumgebung für domänenübergreifende LLM-Agenten</b><br>
  Nicht nur stärker werden — sondern verbessern, <b>wie</b> man stärker wird.
</p>

<p align="center">
  <a href="#schnellinstallation--einstieg"><img src="https://img.shields.io/badge/Installation-One--URL%20Agent%20Skill-f28c45?style=flat-square" alt="One-URL Agent Install Skill"></a>
  <a href="#release-roadmap--phasen-gates"><img src="https://img.shields.io/badge/Release-rsia--v1.0--kernel-149954?style=flat-square" alt="Release"></a>
  <a href="#kernarchitektur-dual-loop-kognition--kontrollierte-evolution"><img src="https://img.shields.io/badge/Architektur-Dual--Loop%20RSI-007ec6?style=flat-square" alt="Architektur"></a>
  <a href="#zweischichtige-fakten-asset-pipeline--versionsevolution"><img src="https://img.shields.io/badge/Datenebene-Fakten%20%E2%86%94%20Assets-00897b?style=flat-square" alt="Zweischichtige Pipeline"></a>
  <a href="#autonomiestufen-b0l5"><img src="https://img.shields.io/badge/Autonomie-B0--L5%20Stufen-2e7d32?style=flat-square" alt="Autonomiestufen B0-L5"></a>
  <a href="docs/generated-ledger.md"><img src="https://img.shields.io/badge/Nachweis-Maschinell%20gepr%C3%BCft-e65100?style=flat-square" alt="Maschinell generiertes Prüfprotokoll"></a>
  <a href="https://acosmi.com"><img src="https://img.shields.io/badge/Website-Acosmi-0052d9?style=flat-square" alt="Website"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/Lizenz-Source--Available%20(Non--Commercial)-4c6ef5?style=flat-square" alt="Lizenz"></a>
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  <b>Deutsch</b> ·
  <a href="README.fr.md">Français</a> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.pt.md">Português</a> ·
  <a href="README.ru.md">Русский</a>
</p>

**RSIAgent** ist eine eigenständige, in **Rust** entwickelte Laufzeitumgebung für kontrollierte rekursive Selbstverbesserung (Controlled Recursive Self-Improvement Runtime). Sie entkoppelt die **Online-Aufgabenausführung** strikt von der **Offline-Governance der Selbstevolution**: Coding-Assistenten, universelle Agenten und vertrauenswürdige Hosts (wie Claude Code, Cursor, Codex, Antigravity, OpenCode sowie eigene Geschäftsagenten) verbinden sich über **stdio MCP, lokales HTTP und CLI** mit einer einheitlichen, lokal-orientierten Single-Writer-Laufzeit (`Prepare → Feedback → Proposal → Evaluation → Release → Application`). Unter strengen Rollengrenzen, Root-Budgets und unabhängigen Abnahme-Gates wird Erfahrung in dauerhafte, vererbbare Verbesserungen sowohl für **Aufgabenfähigkeiten (`Skill`)** als auch für **die Meta-Verbesserungsstrategie selbst (`Improver`)** überführt. **Konzentrieren Sie sich auf Ihre Geschäftslogik — ohne die Infrastruktur für Selbstverbesserung für jedes Szenario neu bauen zu müssen.**

> **Aktuelles Release (2026-12-18):** Stage-A-0a-Tag [`rsia-v1.0-kernel`](https://github.com/acosmi/RSIAgent/releases/tag/rsia-v1.0-kernel) (`97d4c050`) ist mit **4/4 grünen Remote-GitHub-Actions-CI-Workflows** (`Rust CI`, `Dependency audit`, `Non-Rust delivery`, `Offline build kit`) auf Basis des normativen Plans **v4.7** (`6e0ef9e3...`) veröffentlicht. Maschinell erzeugte Nachweisbücher: [docs/generated-ledger.md](docs/generated-ledger.md) · [reports/generated-ledger.json](reports/generated-ledger.json).  
> **Explizite Grenzen:** `guarantee_tier: default_local_single_tenant` · `host_claims: none (reference_host_structural_only)` · `review_independence: ci_isolated_single_author` · `effect: not_claimed`. Der Kernel-Abschluss impliziert weder eine Live-Zertifizierung externer Hosts (Stage A-0b), noch gemessene Gewinne kostenpflichtiger Modelle (Gate 0 / E14–E15) oder den dynamischen Phase-2-Speicher (`v2.0-memory`).

---

## Schnellinstallation & Einstieg

### 1. One-URL-Agent-Installation (Empfohlen — Vollständige End-to-End-Einrichtung)

Übergeben Sie Ihrem Coding-Agenten (**Antigravity, Claude Code, Cursor, Codex, OpenCode**) diese einzige URL, um das gesamte Setup automatisch auszuführen (Vorabprüfung, fest gepinnte Toolchain `1.98.1`, `--locked`-Build von `rsia-v1.0-kernel`, `0700`-Datenverzeichnis, stdio-MCP- oder lokaler HTTP-Daemon-Konfiguration sowie Live-Verifizierung):

```text
https://raw.githubusercontent.com/acosmi/RSIAgent/main/skills/install-rsiagent/SKILL.md
```

- Lokale Kopie im Repository: [skills/install-rsiagent/SKILL.md](skills/install-rsiagent/SKILL.md) (Linux / macOS; enthält `rsproxy.cn`-Optionen für Rustup + Cargo-Sparse-Mirrors in Festlandchina sowie benutzerdefinierte `RSIA_REPO_URL`-Spiegel mit exakter Commit-Prüfung).

### 2. Manuelle Schnellinstallation (Linux / macOS)

```bash
git clone https://github.com/acosmi/RSIAgent.git && cd RSIAgent
git checkout --detach rsia-v1.0-kernel
cargo build --release --locked -p rsia
install -d -m 0755 ~/.local/bin && install -m 0755 target/release/rsia ~/.local/bin/rsia
install -d -m 0700 ~/.local/share/rsiagent
```

Verbindung über **stdio MCP** (nutzt das Modellkontingent Ihres Host-Agenten, `$0` externe API-Kosten):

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

### 3. CLI- & Service-Einstiegspunkte

Die CLI (`apps/rsia`) trennt Agent-Werkzeugschnittstellen strikt von authentifizierten Verwaltungs- und Prüfoperationen (der Standard-Bootstrap verwendet `model_id = "disabled"` und `ToolOnly`-Fähigkeiten; ohne konfigurierte HTTP-Tokens liefert Loopback-`GET /healthz` `200 {"status":"ok"}`, während `/v1/health` und alle sensiblen `/v1/*`-Routen fail-closed mit `503 authentication_not_configured` antworten). Da sowohl `rsia mcp` als auch `rsia serve` eine exklusive Betriebssystem-Sperre (`.rsia.lock`) auf dem `--data`-Verzeichnis anfordern, dürfen beide niemals gleichzeitig auf dasselbe Verzeichnis laufen:

- `rsia mcp` — stellt die vier Agent-MCP-Tools (`evo_prepare`, `evo_feedback`, `evo_propose`, `evo_inspect`) über **stdio** (`transport-io`) mit beim Start fixierter Agent-Identität bereit (`--namespace` standardmäßig `default`, `--actor` standardmäßig `stdio-agent`; akzeptiert keine Auth-Tokens).
- `rsia serve` — startet die authentifizierte lokale HTTP-API (`/v1/tools/*`, `/v1/host/*`, `/v1/manage/*`) samt Standard-Health-Probes (`--bind` standardmäßig `127.0.0.1:7788`, `--namespace` standardmäßig `default`; stets einen Pfad innerhalb eines dedizierten `0700`-Verzeichnisses statt eines bloßen Dateinamens übergeben; liest bis zu 4 paarweise verschiedene Rollen-Token-Umgebungsvariablen `RSIA_HTTP_TOKEN`, `RSIA_HOST_TOKEN`, `RSIA_ADMIN_TOKEN`, `RSIA_EVALUATOR_TOKEN`, jeweils `16..=4096` Bytes):
  - `GET /healthz` — nebenwirkungsfreier, unauthentifizierter Liveness-Check, strikt fail-closed auf Loopback-Peers beschränkt (sonst `403`; ignoriert Forwarding-Header; liefert `503 shutting_down` während des `SIGINT`/`SIGTERM`-Shutdown-Drains).
  - `GET /v1/health` — authentifizierter (`Agent | Host | Admin | Evaluator`), rein lesender Status-Endpunkt für `version`, `git_sha`, die 7 eingefrorenen `schema_digests`, `guarantee_tier`, `capability_level`, `host_claims`, `bank_epoch_id` und `enabled_capabilities`.
- `rsia manage <operation>` — übermittelt oder inspiziert authentifizierte Verwaltungs- und Evolutionsjobs (`--url` standardmäßig `http://127.0.0.1:7788`; liest `RSIA_MANAGEMENT_TOKEN` aus der Umgebung; unterstützt `--request-file` und `--job-id`).
- `rsia review --kind <typed_candidate|stage_fact|formal_report> --id <id> [--detail metadata|exact]` — prüft gespeicherte Kandidaten, Stage-Fakten und formale Berichte über den authentifizierten Nur-Lese-Pfad `Role::Admin` (liest `RSIA_MANAGEMENT_TOKEN`, passend zu `RSIA_ADMIN_TOKEN`).

### 4. Standard-7-Schritte-Host-Schleife

1. **Laufzeit starten** — RSIAgent via stdio MCP (`rsia mcp`) oder lokalem HTTP (`rsia serve`) starten und Bereitschaft über MCP-Handshake oder `/healthz` & `/v1/health` prüfen.  
2. **Prepare** — Aufgabenziel + Host-Fähigkeiten übermitteln → versionsfixierten aktiven Skill-Snapshot erhalten.  
3. **Aufgabe ausführen** — Aufgabe im Host-Agenten ohne Blockierung durch den Evolutionspfad ausführen.  
4. **Feedback** — Ergebnis und Fehlerklasse melden (Schlussfolgern, Domänenwissen, Werkzeugnutzung usw.).  
5. **Proposal** — Lernbare Fehler erzeugen begrenzte Kandidaten mit Evidenz, Anwendungsbereich und Gegenbeispielen.  
6. **Evaluate & Release** — Unabhängige `Evaluator`-Abnahme → `Approved` → `Canary` → `Active`.  
7. **Application-Belege** — Nachfolgende Läufe protokollieren `Returned → Attached → Observed → VerifiedBenefit`.

### 5. Repository-Struktur

```text
apps/rsia           CLI- & Daemon-Einstieg (serve / mcp / manage / review)
crates/evo-core     Reine Domänenverträge, Rollenrechte, Zustandsmaschinen & Abnahmeregeln
crates/evo-storage  Single-Writer-Persistenz (eingefroren 0001..0008), Nur-Lese-Prüfung, Herkunfts- & Budget-Ledger
crates/evo-engine   Kontrollierte Verbesserungsjobs, Replay-Evaluation, Probe-Compose (HS01-04/08) & Kandidatenevolution
crates/evo-mcp      stdio-MCP-Adapter (Agent-Tools strikt von Verwaltungsflächen isoliert)
crates/evo-http     Authentifizierter lokaler HTTP-Dienst (/v1/*, /healthz, /v1/health)
skills/             One-URL-Agent-Installations- & Setup-Skill (skills/install-rsiagent/SKILL.md)
governance/         Menschliche Entscheidungstabelle (decisions.toml) für deterministische Ledger-Erzeugung
reports/            Abgeleiteter Support-Scope-Index (support-scope.json) & maschinelles Ledger (generated-ledger.json)
scripts/            Verifikations- & CI-Drift-Prüfskripte (gen_ledger.py, check_harness2_v123.py, check_rustsec_gate.py, check_support_scope.py, check_build_inputs.py)
docs/               Maschinell erzeugtes Ledger (generated-ledger.md), Implementierungsprotokoll & Abhängigkeitsregister
```

---

## Kernarchitektur: Dual-Loop-Kognition & kontrollierte Evolution

„Agenten-Selbstverbesserung“ bedeutet heute meist ad-hoc Reflexions-Prompts oder eine nur wachsende Skill-Bibliothek (`Add only`), die Latenzen aufbläht und widersprüchliche oder verrauschte Anweisungen einschleust (Library Drift). Inspiriert von kognitiven Zwei-Prozess-Architekturen (**System 1 schnelle Ausführung + System 2 langsame Evolution**) teilt RSIAgent Laufzeitausführung und rekursive Evolution in zwei Schleifen mit klar getrennten Latenz- und Autoritätsgrenzen:

```text
Externe Aufgaben-Agenten / Multi-Host-Clients (Claude Code / Cursor / Codex / Antigravity / Custom Agents)
        │  stdio MCP · HTTP (/v1/*, /healthz, /v1/health) · CLI
        ▼
┌──────────────────────────────────────────────────────────────────────┐
│ RSIAgent Runtime (Rust) — Eine Runtime · Single-Writer-SQLite-Ebene  │
│                                                                      │
│  [System 1 · Online-Schnellpfad]  Prepare-Snapshot ──► Ausführung    │
│                                   ──► Feedback & 4-Stufen-Belege     │
│                                       (keine Evolutionsblockade)     │
│                                           │                          │
│                                           ▼ Nicht vertrauenswürdig   │
│  [System 2 · Offline-Evolution]   Zuordnung lernbarer Fehler         │
│                                   ──► Replay / Opt-in Probe-Compose  │
│                                   ──► Vorschläge & Gegenbeispiele    │
│                                   ──► Unabhängige Evaluator-Abnahme  │
│                                   ──► Freigabe / Canary / Active     │
└──────────────────────────────────────────────────────────────────────┘
```

| Dimension | System 1: Online-Ausführungsschleife (Schnellpfad) | System 2: Kontrollierte rekursive Evolutionsschleife (Langsampfad) |
| --- | --- | --- |
| **Verantwortung** | Begrenzten aktiven Skill-Snapshot für Ziel + Host-Fähigkeiten zusammenstellen und Ausführungs-Traces unverändert erfassen | Lernbare Fehler aus gesammelten Traces identifizieren; neue Kandidaten offline erzeugen, erneut abspielen, optional probe-composen (standardmäßig AUS), filtern und bewerten |
| **Modell-Overhead** | Standardmäßig null zusätzliche LLM-Aufrufe (`ToolOnly`-Snapshot-Zusammenstellung); blockiert nie den kritischen Host-Pfad | Asynchrone Job-Planung, strikt begrenzt durch Root-Budgets (`Budget`), vollständige Fehler-Nenner und wiederherstellbare Leases |
| **Zielobjekte** | Eingefrorener Nur-Lese-Aktiv-Snapshot + Append-only-Stage-Fakten und Belege | Versionierte **Skill** (Aufgabenmethode) und **Improver** (`evo.strategy.v1` Meta-Verbesserungsstrategie-JSON) |
| **Sicherheitsgrenze** | Externe Eingaben und Traces gelten strikt als **nicht vertrauenswürdige Daten**, niemals als ausführbare Anweisungen oder Selbstautorisierung | Unabhängige `Evaluator`-Abnahme + menschliche Freigabe / Canary / atomares Release; Kandidaten genehmigen sich niemals selbst |

---

## Zweischichtige Fakten-Asset-Pipeline & Versionsevolution

Aufbauend auf langfristigen Produktivitäts- und Software-Engineering-Speicherkonzepten vermeidet RSIAgent vage Zusammenfassungen oder unbereinigte Skill-Sammlungen. Jeder Aufgaben-Trace speist eine **zweischichtige Pipeline mit bidirektionaler Herkunftsverfolgung** sowie eine **Versions-Evolutionskette**:

### 1. Unveränderte Stage-Fakten ↔ Schwellwertgeprüfte evolvierbare Assets

| Schicht | Was erfasst wird | Aufnahmepolitik | Struktur- & Governance-Vertrag |
| --- | --- | --- | --- |
| **Faktenschicht (`StageFact` & Belege)** | Was im Lauf tatsächlich geschah: Ziel, Tool-Trace, Erfolgs-/Fehlerklasse, Parameter-Kürzungsabdeckung (`HS07`) und vierstufige Anwendungsbelege | **Vollständige unveränderte Aufbewahrung ohne Schwelle** (append-only, unveränderlich) | Verfolgt `Returned → Attached → Observed → VerifiedBenefit`; bewahrt positive wie negative Ergebnisse |
| **Asset-Schicht (`Skill` & `Improver`)** | Wiederverwendbare Ansätze für künftige Aufgaben (**Skill**) und Meta-Strategien für künftige Verfeinerung (**Improver**) | **Strenge Gate-gestützte Aufnahme** (muss Gegenbeispiel-Prüfungen & unabhängige Evaluation bestehen) | **Skill**: eng begrenzter Text-Skill (Evidenz + Gültigkeitsgrenze + Gegenbeispiel)<br>**Improver**: evolvierbares Strategie-JSON (`evo.strategy.v1`) für Verfeinerung, Filterung und Abnahme von Erfahrungen |

- **Bidirektionale Herkunft & kaskadierender Widerruf**: Jeder abgeleitete Kandidat (`Skill` oder `Improver`) und jede Optimierungshistorien-Beobachtung (`HS04`) ist kryptografisch und relational an seine vorgelagerten Stage-Fakten und Evidenz-IDs gebunden. Wird vorgelagerte Evidenz kompromittiert oder widerrufen, führt die Runtime einen kaskadierenden Widerruf samt Bereinigung über alle abgeleiteten Assets durch.
- **Vollständige Lebenszyklus-Pflege von Skills (nicht „Add Only“)**: Skills sind versionierte Kandidaten mit vollständigem Lebenszyklus. RSIAgent verfolgt den nachgelagerten Nutzen über `Application`-Belege, erzwingt Kapazitätsgrenzen je Claim und Instanz, deckelt aktive Skills pro `Prepare`-Snapshot und entfernt oder archiviert Assets mit geringem Nutzen anhand gemessener Wirksamkeit statt nach Alter.

### 2. Warum Versions-Evolutionskette & Gegenbeispiele entscheidend sind (Zusammenfassungen ≠ Lernen)

Bei langfristigem Programmieren und komplexer Werkzeugnutzung gehen in reinen Textzusammenfassungen unweigerlich **verworfene Versuche**, **negative Trajektorien** und **Zwischenstände außerhalb von `HEAD`** verloren. RSIAgent erzwingt eine exakte Evolutionslinie:

- **Begrenzte atomare Edits & Zustandskette**: Kandidaten durchlaufen `Proposed → Validated → AcceptancePassed → Approved → Canary → Active` (sowie `Retired / Rejected / Revoked`) und bewahren den genauen Diff, Hypothesen-Annotationen pro Änderung (`HS03`) sowie die Begründung jeder Revision, statt Historie zu überschreiben.
- **Gegenbeispiele erster Klasse**: Jeder Skill-Vorschlag muss explizite Gültigkeitsgrenzen und Gegenbeispiele nennen, damit künftige Läufe wissen, *wann* eine Methode anzuwenden ist und *wann nicht*.
- **Strukturelle vs. effektive Rekursion**: Die Änderung des Verbesserungsmechanismus (**Strukturelle Rekursion**) wird getrennt von dem Nachweis verfolgt, dass der neue `Improver` bei gleichem Budget, auf zurückgehaltenen Generalisierungsaufgaben (Held-out) und ohne Regressionen bei zuvor gelösten Aufgaben tatsächlich nützlichere Folge-Skills erzeugt (**Effektive Rekursion**).

---

## Autonomiestufen (`B0–L5`)

Diese Stufen bewerten, **wer Verbesserungsentscheidungen steuert und wie tief die Evolution reicht** — nicht die reine Intelligenz des Basismodells:

| Stufe | Bezeichnung | Bedeutung in RSIAgent |
| --- | --- | --- |
| **B0** | Aufgabeninterne Korrektur | Korrigiert nur die aktuelle Ausgabe — kein sitzungsübergreifender Kandidat |
| **L1** | Ausführungsautonomie | Wendet vom Menschen vorgegebene dauerhafte Updates (Skills oder Policy-Patches) innerhalb von Governance-Grenzen an |
| **L2** | Strategieautonomie | Wählt eigenständig zwischen zulässigen Verbesserungsmethoden (`evo.strategy.v1` Improver) |
| **L3** | Erfahrungsakquise | Entscheidet anhand von `Feedback`-Fehlerklassen und Lernzustand, was als Nächstes gelernt oder geübt wird |
| **L4** | Umgebungsanpassung | Passt sich fortlaufend anhand vierstufiger `Application`-Belege (`Attached → Observed → VerifiedBenefit`) an |
| **L5** | Rekursive Meta-Verbesserung | Entwickelt den **Improver selbst** weiter — also wie Erfahrung verfeinert, gefiltert und abgenommen wird — und vererbt dieses Verfahren an Folgegenerationen |

---

## Engineering-Prinzipien kontrollierter Evolution

**Eine geschlossene Strukturschleife, unabhängige Nutzennachweise und ein sicher betreibbares Produkt sind drei unabhängige Gates — keines ersetzt ein anderes.**

1. **Eine Laufzeit, Single-Writer-Datenebene, Multi-Host-Isolation**  
   Ein gemeinsamer Single-Writer im Datenverzeichnis (`.max_connections(1)` + `WAL` + `synchronous=FULL` + Lock-Datei) serialisiert Schreibzugriffe, ergänzt durch einen sicheren Nur-Lese-SQLite-Reader zur Inspektion. Zugriffe werden nach `namespace`, `actor` und fünf expliziten Rollen (`Agent` / `Host` / `Evaluator` / `Admin` / `Worker`) isoliert.
2. **Erfahrung muss realen nachgelagerten Nutzen beweisen**  
   Die Laufzeit trennt `Returned → Attached → Observed → VerifiedBenefit`-Belege, kombiniert positive und negative Evidenz samt Gegenbeispielen und lehnt Selbstauskünfte von Modellen als Lernbeweis ab.
3. **Prognosen müssen sich an Held-out-Realität messen (Frühablehnung erlaubt, Frühfreigabe verboten)**  
   Historisches Replay und Offline-Simulation dienen nur der begrenzten Vorauswahl. Ein formaler Nutzen erfordert eine unabhängige Evaluation über feste Schutzanker und rotierende Held-out-Aufgaben unter Mindeststichprobe, Gewinnuntergrenze, Regressionsobergrenze und Gesamtkostenverhältnis.
4. **Evolution umgeht niemals die Governance**  
   Root-Budgets, Lease-Wiederherstellung, menschliche Freigabe und atomares Release steuern jeden Zustandsübergang. Kandidaten sind auf evolvierbaren Text und `evo.strategy.v1`-JSON beschränkt — niemals beliebiger ausführbarer Code, unbeaufsichtigte Selbstveröffentlichung oder unbudgetierte kostenpflichtige Modellaufrufe.

---

## Release-Roadmap & Phasen-Gates

RSIAgent folgt strikten, evidenzgestützten Meilensteinen unter der Garantiestufe `default_local_single_tenant` (Enterprise-Multi-Tenant-Funktionen liegen außerhalb des aktuellen v1.0–v2.1-Umfangs):

| Meilenstein / Tag | Phase | Status | Umfang & hartes Gate |
| --- | --- | --- | --- |
| **`rsia-v1.0-kernel`** | **A-0a** | **Veröffentlicht (`97d4c050`, 4/4 Remote-CI grün)** | Phase-1-Kern für kontrollierte Evolution, eingefrorene Migrationen `0001..0008`, `pending_recheck = 0`, 5 Kapazitätspunkte abgeschlossen, `HS01–HS04 / HS07 / HS08`, `V121–V123.a/b/c`, `/healthz` & `/v1/health`, maschinell generiertes Ledger + CI-Drift- & RustSec-Waiver-Gates (`host_claims: none`, `R1: ci_isolated_single_author`). |
| **Externe Host-Zertifizierung** | **A-0b** | Nächster Schritt (2-Wochen-Track, nicht blockierend) | Live-Verifikation externer Hosts (z. B. Codex / Claude Code) mit Versions-/Binary-/Fähigkeits-Pinning und Drift-Ablauf (`60d stale / 90d blocked`). |
| **Wert-Falsifikation** | **Gate 0** | Nächster Schritt (Hartes Go/No-Go vor Phase 2) | Kontrollierter Echtmodell-Test mit gleichem Budget (`Mem-Min` vs. `No-Mem-Matched`, harte Obergrenze `$450`) mit vorregistrierten gruppensequenziellen Stop-Loss-Regeln vor Beginn von Phase 2. |
| **`rsia-v2.0-memory`** | **A-1 / A-2** | Durch Gate 0 gegatet | Dynamisches Speichersubstrat der Standardstufe (`0009`), `PrepareV2`, Laufzeit-Speicherslot, Natural-Key-Scope-Promotion, `rsia-checkpoint` und deterministische Simulation (DST) über 10.000 Seeds. |
| **`rsia-v2.1-evolved`** | **A-3** | Durch A-2 gegatet | Leave-one-out-Ablations-Neubewertung von bedingter Erfahrung → Kandidaten-Skill und formale Rollback-SLA (`POST /v1/formal/release.rollback`). |

---

## Forschungsbasis & Engineering-Referenzen

Auf Grundlage des normativen **RSIAgent v4.7 Engineering Implementation Plan** entwickelt dieses Repository eine eigenständige Clean-Room-Rust-Implementierung, inspiriert durch folgende Forschungsarbeiten und öffentliche Referenzsysteme:

- **[Dream-RSI: Recursive Self-Improvement through Evolving Worlds](https://arxiv.org/pdf/2609.14858v1)** *(Paper)*  
  [arXiv:2609.14858 · v1](https://arxiv.org/pdf/2609.14858v1): Inspiriert die Entkopplung von Generierung und Exploration, historisches Explorations-Replay, Offline-„Dreaming“-Simulation und Strategiefilterung.  
  Institutionen: Google, Google DeepMind, University of Maryland (UMD), University of Virginia (UVA); Autoren u. a. Tong Zheng, Zheng Zhang.

- **[The Last AI Built by Humans: Toward Genuine Recursive Self-Improvement](https://arxiv.org/pdf/2609.11873v2)** *(Paper)*  
  [arXiv:2609.11873 · v2](https://arxiv.org/pdf/2609.11873v2): Inspiriert die B0–L5-RSI-Autonomietaxonomie, lernzustandsabhängige Erfahrungsakquise (L3) sowie generationsübergreifende Vererbung und Meta-Verfeinerung des Verbesserungsverfahrens (L5).  
  Institutionen: Shanghai Jiao Tong University, Theseus Labs, Tsinghua University, ByteDance, ModelBest, Xiaohongshu, Shanghai AI Lab, Humanlaya, Agent-Native Research Lab, Frontis.AI; Autoren u. a. Zhiyuan Liu, Bowen Zhou, Guoliang Li, Fan Wu.

- **[Memory Beyond Recall](https://arxiv.org/abs/2606.09483) & [Tencent-Hunyuan/Hy-Memory](https://github.com/Tencent-Hunyuan/Hy-Memory)** *(Paper & öffentliches Referenzsystem)*  
  [arXiv:2606.09483](https://arxiv.org/abs/2606.09483) (EMNLP 2026) und Tencent Hunyuans [Hy-Memory / MemHub](https://github.com/Tencent-Hunyuan/Hy-Memory): Inspirieren die kognitive Trennung von System 1 / System 2, die zweischichtige `Session Fact ↔ Reusable Experience`-Pipeline mit bidirektionaler Herkunft, die Diff-Chain-Philosophie für Coding-Trajektorien sowie das lokal-orientierte Single-Writer-Multi-Host-Laufzeitmodell.

- **[Harness²](https://arxiv.org/abs/2610.14224v1) & [google-research/harness2](https://github.com/google-research/harness2/tree/1cfe254e8d25b15f37048c3730134686abe60335)** *(Paper & öffentliches Referenzsystem, fixierter Commit `1cfe254e`, Apache-2.0)*  
  Inspiriert die Phase-1-Clean-Room-Mechanismen `HS01` (Opt-in `development.probe_compose`), `HS02` (begrenzte Geschwister-Vorschlagsvielfalt), `HS03` (Hypothesen-Annotationen pro Edit), `HS04` (Herkunfts-/Unsicherheitsbindungen in `OptimizationHistory`), `HS07` (Parameter-Kürzungsbuchhaltung) und `HS08` (4-stufige Root-Budget-Buchhaltung mit vollständigen Fehler-Nennern), geprüft durch `V121–V123` (`HS05` / `HS06` bleiben in Phase 1 ausgeschlossen). Zahlen aus Upstream-Papern/READMEs sowie Demo-Läufe sind strikt aus RSIAgent-Nachweisen und Schwellwerten ausgeschlossen.

- **[RSI-Harness](https://github.com/CosmosMind-ai/RSI-Harness/tree/33c4f8dfac4359987f2e814e187de67c332498de)** (fixierter Commit `33c4f8df`) & **[Microsoft SkillOpt](https://github.com/microsoft/SkillOpt/tree/79124b37e9a6371e13b753f8bcd7adb1e493ade1)** (fixierter Commit `79124b37`)  
  Inspirieren versionierte Asset-Verwaltung, Destillation historischer Erfahrungen, Trajektorien-Zuordnung und begrenzte Skill-Verfeinerung; Upstream-Laufzeiten werden nicht pauschal übernommen, und Upstream-Benchmarks gelten nicht als Wirkungsnachweis dieses Repositories.

---

## Verifikationspfad & Geltungsgrenzen

**G0–G5-Stufen-Gates** und **V001–V123-Verifikationsszenarien** schreiten bereichsweise voran: beginnend bei End-to-End-Aufgaben zur Konfigurationsprioritäts-Lokalisierung, über historisches Replay, Probe-Compose & Herkunfts-Compliance (`V121–V123`), Curriculum-Lernen, kontrollierte L5-Meta-Verbesserungsexperimente bis hin zu Multi-Host-Kompatibilität, Fehlerwiederherstellung und Betriebssicherheit.

Dieses Repository ist eine **Laufzeit- und Vertragsschicht** — keine Codebasis zum Training von Modellgewichten und keine offizielle Reproduktion der zitierten Paper oder Referenz-Repositories. Wir danken den jeweiligen Forschenden und Community-Mitwirkenden.

**Im aktuellen Stand enthalten (Stage A-0a / `rsia-v1.0-kernel` Kernel-Abschluss):**

- Workspace-Crates `evo-core`, `evo-storage`, `evo-engine`, `evo-mcp`, `evo-http` sowie die `rsia`-CLI (`serve` / `mcp` / `manage` / `review`)
- Eingefrorenes Phase-1-SQLite-Schema (`0001, 0002, 0004, 0005, 0006, 0007, 0008`; kein `0003`, kein Phase-2 `0009`), Single-Writer-Persistenz, sichere Nur-Lese-SQLite-Inspektion, Single-Source-Management-Registry, Fail-closed-Takt- & Reparatur-Herkunfts-Gates (`§7.2.3`) und geschlossene Kapazitätsbuchhaltung über alle `CapacityItem`-Scopes (null fingierte Produzenten)
- Phase-1-`Harness²`-Mechanismen (`HS01` Opt-in `development.probe_compose.{enable,disable}`, `HS02`, `HS03`, `HS04`, `HS07`, `HS08`) mit automatisierten `V121`, `V122.a–g` sowie dualen Python- + Rust-`V123.a/b/c`-Testsuiten
- Nebenwirkungsfreies `GET /healthz` und authentifiziertes schreibfreies `GET /v1/health` mit sauberem Shutdown-Drain
- Deterministisches maschinell generiertes Ledger (`governance/decisions.toml` + `scripts/gen_ledger.py` → `docs/generated-ledger.md` & `reports/generated-ledger.json`), `pending_recheck = 0`, `open_pr_records = 0` sowie CI-Gates `ledger-drift-check` / `V123` / `check_rustsec_gate` / Migrations-Prüfsummen
- Fixierte Toolchain, gesperrte Build-Eingaben, Non-Rust-Lieferregister, gesperrte Abhängigkeits-Lizenzherkunft (null Copyleft) und geprüfte Projektlizenz-Wächter

**Explizit nicht beansprucht (Stand 2026-12-18):**

- Live-Zertifizierung externer Hosts (Codex / Claude Code; externe `E06`- und `E16.4`-Slices bleiben bis Stage A-0b `blocked_or_waived`; `host_claims = "none (reference_host_structural_only)"`)
- Unabhängige zweite menschliche Abnahme (`review_independence = "ci_isolated_single_author"`)
- Live-Experimente mit kostenpflichtigen Modellen, gemessene effektive Rekursionsgewinne oder empirische Gate-0- / `E14`- / `E15`-Ergebnisse (`effect = not_claimed`; Standard-Geldbudget ist `0`)
- Enterprise-Multi-Tenant-Garantien (`guarantee_tier = "default_local_single_tenant"`) oder dynamische Phase-2-Speicherfunktionen (`0009` / `PrepareV2` / `v2.0-memory`)
- Produktive Schreibpfade für `repair_template.register` / `direction_hint.register` (`400 management_operation_not_wired`), `HS05` / `HS06` (in Phase 1 ausgeschlossen) oder produktive Freigabe/Canary/`Active` auf Basis nicht-produktiver Evaluation

---

## Lizenz

RSIAgent ist unter einer forschungs- und community-freundlichen, nicht-kommerziellen Source-Available-Lizenz (`source_available_personal_noncommercial_free`) verfügbar. Die Datei [`LICENSE`](LICENSE) im Wurzelverzeichnis regelt alle Nutzungsrechte: persönliches Lernen, akademische und wissenschaftliche Forschung, Lehre, Benchmarking sowie interne nicht-kommerzielle technische Evaluierung (durch Einzelpersonen, Universitäten, Forschungseinrichtungen, gemeinnützige Organisationen oder Engineering-Teams) sind kostenfrei; Open-Source-Forks, akademische Reproduktionsartefakte und das nicht-kommerzielle Teilen von Änderungen in der Community sind zulässig, sofern der ursprüngliche Urheberrechtshinweis und [`LICENSE`](LICENSE) erhalten bleiben; der produktive kommerzielle Einsatz von RSIAgent, das Anbieten als kostenpflichtiger oder verwalteter Cloud-/SaaS-Dienst sowie das Einbetten oder Vertreiben in kommerziellen Produkten oder umsatzgenerierenden Diensten erfordern die vorherige schriftliche Genehmigung von Acosmi ([fushihua@acosmi.com](mailto:fushihua@acosmi.com), [https://acosmi.com](https://acosmi.com)). Lizenzen und Hinweise Dritter gelten für deren jeweilige Bestandteile fort. Workspace-Crates bleiben unveröffentlicht.
