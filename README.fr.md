<p align="center">
  <img src="docs/assets/rsia-banner.jpg" alt="RSIAgent" width="100%">
</p>

<h1 align="center">RSIAgent</h1>

<p align="center">
  <b>Moteur d'exécution contrôlée d'auto-amélioration récursive pour agents LLM multi-domaines</b><br>
  Ne pas seulement devenir plus performant — améliorer la <b>manière</b> de devenir plus performant.
</p>

<p align="center">
  <a href="#installation-rapide--démarrage"><img src="https://img.shields.io/badge/installation-One--URL%20Agent%20Skill-f28c45?style=flat-square" alt="One-URL Agent Install Skill"></a>
  <a href="#feuille-de-route--jalons-contrôlés"><img src="https://img.shields.io/badge/version-rsia--v1.0--kernel-149954?style=flat-square" alt="Version"></a>
  <a href="#architecture-centrale--cognition-à-double-boucle--évolution-contrôlée"><img src="https://img.shields.io/badge/architecture-RSI%20double%20boucle-007ec6?style=flat-square" alt="Architecture"></a>
  <a href="#pipeline-bicouche-faits--actifs--chaîne-dévolution"><img src="https://img.shields.io/badge/donn%C3%A9es-faits%20%E2%86%94%20actifs-00897b?style=flat-square" alt="Pipeline bicouche"></a>
  <a href="#échelle-dautonomie-b0l5"><img src="https://img.shields.io/badge/autonomie-%C3%A9chelle%20B0--L5-2e7d32?style=flat-square" alt="Échelle d'autonomie B0-L5"></a>
  <a href="docs/generated-ledger.md"><img src="https://img.shields.io/badge/registre-v%C3%A9rifi%C3%A9%20par%20machine-e65100?style=flat-square" alt="Registre vérifié par machine"></a>
  <a href="https://acosmi.com"><img src="https://img.shields.io/badge/site%20web-Acosmi-0052d9?style=flat-square" alt="Site web"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-Source--Available%20(Non--Commercial)-4c6ef5?style=flat-square" alt="Licence"></a>
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <b>Français</b> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.pt.md">Português</a> ·
  <a href="README.ru.md">Русский</a>
</p>

**RSIAgent** est un moteur d'exécution indépendant en **Rust** dédié à l'auto-amélioration récursive contrôlée (Controlled Recursive Self-Improvement Runtime). Il découple strictement **l'exécution de tâches en ligne** de **la gouvernance hors ligne de l'auto-évolution** : les assistants de code, agents généralistes et hôtes de confiance (tels que Claude Code, Cursor, Codex, Antigravity, OpenCode et vos agents métier personnalisés) se connectent via **stdio MCP, HTTP local et CLI** à un runtime unifié local-first à écrivain unique (`Prepare → Feedback → Proposal → Evaluation → Release → Application`). Sous des frontières de rôles strictes, des budgets racines et des jalons d'acceptation indépendants, l'expérience se transforme en améliorations durables et transmissibles portant à la fois sur **les compétences métier (`Skill`)** et sur **la méta-stratégie d'amélioration elle-même (`Improver`)**. **Concentrez-vous sur votre logique métier — sans reconstruire une infrastructure d'auto-amélioration pour chaque scénario.**

> **Version actuelle (2026-12-18) :** le tag Stage A-0a [`rsia-v1.0-kernel`](https://github.com/acosmi/RSIAgent/releases/tag/rsia-v1.0-kernel) (`97d4c050`) est publié avec **4/4 workflows GitHub Actions CI au vert** (`Rust CI`, `Dependency audit`, `Non-Rust delivery`, `Offline build kit`), conformément au plan normatif **v4.7** (`6e0ef9e3...`). Registres de vérification automatisés : [docs/generated-ledger.md](docs/generated-ledger.md) · [reports/generated-ledger.json](reports/generated-ledger.json).  
> **Limites explicites :** `guarantee_tier: default_local_single_tenant` · `host_claims: none (reference_host_structural_only)` · `review_independence: ci_isolated_single_author` · `effect: not_claimed`. La clôture du noyau n'implique ni certification d'hôtes externes réels (Stage A-0b), ni gains mesurés sur modèles payants (Gate 0 / E14–E15), ni mémoire dynamique Phase-2 (`v2.0-memory`).

---

## Installation rapide & démarrage

### 1. Installation agent en une URL (Recommandée — Configuration complète de bout en bout)

Transmettez cette unique URL à votre agent de code (**Antigravity, Claude Code, Cursor, Codex, OpenCode**) pour exécuter automatiquement l'installation complète (pré-vérifications, chaîne d'outils figée `1.98.1`, compilation `--locked` depuis `rsia-v1.0-kernel`, répertoire de données `0700`, configuration MCP stdio ou démon HTTP local et vérification en direct) :

```text
https://raw.githubusercontent.com/acosmi/RSIAgent/main/skills/install-rsiagent/SKILL.md
```

- Copie locale dans le dépôt : [skills/install-rsiagent/SKILL.md](skills/install-rsiagent/SKILL.md) (Linux / macOS ; inclut les options miroir `rsproxy.cn` pour Rustup + Cargo sparse en Chine continentale et la prise en charge d'un miroir `RSIA_REPO_URL` personnalisé avec vérification exacte du commit).

### 2. Installation manuelle rapide (Linux / macOS)

```bash
git clone https://github.com/acosmi/RSIAgent.git && cd RSIAgent
git checkout --detach rsia-v1.0-kernel
cargo build --release --locked -p rsia
install -d -m 0755 ~/.local/bin && install -m 0755 target/release/rsia ~/.local/bin/rsia
install -d -m 0700 ~/.local/share/rsiagent
```

Connexion via **stdio MCP** (utilise le quota modèle de votre agent hôte, `$0` de coût API externe) :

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

### 3. Points d'entrée CLI & service

La CLI (`apps/rsia`) sépare strictement les surfaces d'outils agent des opérations authentifiées d'administration et de revue (le démarrage par défaut utilise `model_id = "disabled"` et les capacités `ToolOnly` ; sans jetons HTTP configurés, `GET /healthz` en boucle locale renvoie `200 {"status":"ok"}`, tandis que `/v1/health` et toutes les routes sensibles `/v1/*` échouent de manière sûre avec `503 authentication_not_configured`). Comme `rsia mcp` et `rsia serve` acquièrent tous deux un verrou OS exclusif (`.rsia.lock`) sur le répertoire `--data`, ne les lancez jamais simultanément sur le même répertoire :

- `rsia mcp` — expose les quatre outils MCP agent (`evo_prepare`, `evo_feedback`, `evo_propose`, `evo_inspect`) via **stdio** (`transport-io`) avec une identité Agent figée au démarrage (`--namespace` par défaut `default`, `--actor` par défaut `stdio-agent` ; n'accepte aucun jeton d'authentification).
- `rsia serve` — expose l'API HTTP locale authentifiée (`/v1/tools/*`, `/v1/host/*`, `/v1/manage/*`) et les sondes de santé standard (`--bind` par défaut `127.0.0.1:7788`, `--namespace` par défaut `default` ; passez toujours un chemin à l'intérieur d'un répertoire dédié `0700` plutôt qu'un simple nom de fichier ; lit jusqu'à 4 variables d'environnement de jetons de rôle distincts `RSIA_HTTP_TOKEN`, `RSIA_HOST_TOKEN`, `RSIA_ADMIN_TOKEN`, `RSIA_EVALUATOR_TOKEN`, chacun de `16..=4096` octets) :
  - `GET /healthz` — sonde de vivacité sans effet de bord ni authentification, strictement limitée en fail-closed aux pairs loopback (`403` sinon ; ignore les en-têtes de transfert ; renvoie `503 shutting_down` pendant la vidange d'arrêt `SIGINT`/`SIGTERM`).
  - `GET /v1/health` — point de terminaison d'état en lecture seule authentifié (`Agent | Host | Admin | Evaluator`) renvoyant `version`, `git_sha`, les 7 `schema_digests` gelés, `guarantee_tier`, `capability_level`, `host_claims`, `bank_epoch_id` et `enabled_capabilities`.
- `rsia manage <operation>` — soumet ou inspecte des tâches authentifiées d'administration et d'évolution (`--url` par défaut `http://127.0.0.1:7788` ; lit `RSIA_MANAGEMENT_TOKEN` dans l'environnement ; prend en charge `--request-file` et `--job-id`).
- `rsia review --kind <typed_candidate|stage_fact|formal_report> --id <id> [--detail metadata|exact]` — inspecte les candidats stockés, les faits d'étape et les rapports formels via le canal de revue en lecture seule authentifié `Role::Admin` (lit `RSIA_MANAGEMENT_TOKEN`, correspondant à `RSIA_ADMIN_TOKEN`).

### 4. Boucle hôte cible en 7 étapes

1. **Démarrer le runtime** — lancer RSIAgent via stdio MCP (`rsia mcp`) ou HTTP local (`rsia serve`), puis vérifier la disponibilité via la poignée de main MCP ou `/healthz` & `/v1/health`.  
2. **Prepare** — soumettre l'objectif de tâche + les capacités hôte → recevoir un instantané figé des compétences actives.  
3. **Exécuter la tâche** — exécuter la tâche dans l'agent hôte sans blocage lié au chemin d'évolution.  
4. **Feedback** — remonter le résultat et la classe d'échec (raisonnement, connaissances métier, utilisation d'outils, etc.).  
5. **Proposal** — les échecs exploitables produisent des candidats bornés assortis de preuves, limites d'applicabilité et contre-exemples.  
6. **Evaluate & Release** — acceptation indépendante par `Evaluator` → `Approved` → `Canary` → `Active`.  
7. **Reçus d'application** — les exécutions suivantes enregistrent `Returned → Attached → Observed → VerifiedBenefit`.

### 5. Organisation du dépôt

```text
apps/rsia           Point d'entrée CLI & démon (serve / mcp / manage / review)
crates/evo-core     Contrats métier purs, permissions de rôles, machines à états & règles d'acceptation
crates/evo-storage  Persistance à écrivain unique (migrations gelées 0001..0008), inspection lecture seule, lignage & budget
crates/evo-engine   Tâches d'amélioration contrôlée, évaluation par replay, probe-compose (HS01-04/08) & évolution des candidats
crates/evo-mcp      Adaptateur stdio MCP (outils agent isolés des surfaces d'administration)
crates/evo-http     Service HTTP local authentifié (/v1/*, /healthz, /v1/health)
skills/             Compétence d'installation agent One-URL (skills/install-rsiagent/SKILL.md)
governance/         Table d'arbitrage humain (decisions.toml) pilotant la génération déterministe du registre
reports/            Index dérivé du périmètre pris en charge (support-scope.json) & registre machine (generated-ledger.json)
scripts/            Vérificateurs CI et de dérive (gen_ledger.py, check_harness2_v123.py, check_rustsec_gate.py, check_support_scope.py, check_build_inputs.py)
docs/               Registre généré par machine (generated-ledger.md), journal d'implémentation & registres de dépendances
```

---

## Architecture centrale : cognition à double boucle & évolution contrôlée

Aujourd'hui, « l'amélioration d'agents » se résume souvent à des prompts de réflexion ponctuels ou à une bibliothèque de compétences qui ne fait que grossir (`Add only`) — augmentant la latence tout en injectant des consignes bruitées ou contradictoires (dérive de bibliothèque). Inspiré par les architectures cognitives à double processus (**Système 1 exécution rapide + Système 2 évolution lente**), RSIAgent sépare l'exécution et l'évolution récursive en deux boucles aux latences et autorités distinctes :

```text
Agents de tâches externes / Clients multi-hôtes (Claude Code / Cursor / Codex / Antigravity / Custom Agents)
        │  stdio MCP · HTTP (/v1/*, /healthz, /v1/health) · CLI
        ▼
┌──────────────────────────────────────────────────────────────────────┐
│ RSIAgent Runtime (Rust) — Un runtime · Plan SQLite écrivain unique   │
│                                                                      │
│  [Système 1 · Boucle rapide en ligne]  Prepare ──► Exécution         │
│                                        ──► Feedback & 4 reçus        │
│                                            (zéro blocage d'évolution)│
│                                              │                       │
│                                              ▼ Preuves non fiables   │
│  [Système 2 · Boucle lente hors ligne] Attribution des échecs        │
│                                        ──► Replay / Probe-Compose    │
│                                        ──► Propositions & contre-ex. │
│                                        ──► Acceptation Evaluator     │
│                                        ──► Approbation / Canary / Act│
└──────────────────────────────────────────────────────────────────────┘
```

| Dimension | Système 1 : boucle d'exécution en ligne (chemin rapide) | Système 2 : boucle d'évolution récursive contrôlée (chemin lent) |
| --- | --- | --- |
| **Responsabilité** | Assembler un instantané borné de compétences actives selon l'objectif + les capacités hôte et consigner les traces brutes | Identifier les échecs exploitables dans les traces accumulées ; générer, rejouer, explorer via probe-compose (désactivé par défaut), filtrer et évaluer de nouveaux candidats hors ligne |
| **Surcoût modèle** | Zéro appel LLM supplémentaire par défaut (assemblage `ToolOnly`) ; ne bloque jamais le chemin critique de l'hôte | Ordonnancement asynchrone strictement borné par budgets racines (`Budget`), dénominateurs d'échec complets et baux récupérables |
| **Objets cibles** | Instantané actif gelé en lecture seule + faits d'étape et reçus en ajout seul | **Skill** versionnée (méthode métier) et **Improver** (JSON de méta-stratégie d'amélioration `evo.strategy.v1`) |
| **Frontière de sécurité** | Les entrées externes et traces sont traitées strictement comme **données non fiables**, jamais comme instructions exécutables ou auto-autorisation | Acceptation indépendante par `Evaluator` + approbation humaine / canari / publication atomique ; aucun candidat ne s'auto-approuve |

---

## Pipeline bicouche Faits ↔ Actifs & chaîne d'évolution

S'inspirant de la mémoire d'ingénierie logicielle sur horizon long, RSIAgent refuse les résumés vagues et les accumulations non élaguées. Chaque trace alimente un **pipeline bicouche à provenance bidirectionnelle** et une **chaîne d'évolution versionnée** :

### 1. Faits d'étape bruts ↔ Actifs évolutifs à seuil élevé

| Couche | Contenu enregistré | Politique d'admission | Contrat de structure & gouvernance |
| --- | --- | --- | --- |
| **Couche Faits (`StageFact` & reçus)** | Ce que l'exécution a réellement fait : objectif, trace d'outils, classe de succès/échec, couverture de troncature des paramètres (`HS07`) et reçus d'application en 4 étapes | **Conservation brute sans seuil** (enregistrements immuables en ajout seul) | Suit `Returned → Attached → Observed → VerifiedBenefit` ; conserve les résultats positifs comme négatifs |
| **Couche Actifs (`Skill` & `Improver`)** | Approches réutilisables pour les tâches futures (**Skill**) et méta-stratégies de raffinement futur (**Improver**) | **Admission filtrée à seuil élevé** (contrôles de contre-exemples & évaluation indépendante requis) | **Skill** : compétence textuelle ciblée (preuves + limite d'applicabilité + contre-exemple)<br>**Improver** : JSON de stratégie évolutive (`evo.strategy.v1`) régissant le raffinement, le filtrage et l'acceptation des expériences |

- **Provenance bidirectionnelle & révocation en cascade** : chaque candidat dérivé (`Skill` ou `Improver`) et chaque observation d'historique d'optimisation (`HS04`) est lié cryptographiquement et relationnellement aux faits d'étape et identifiants de preuve en amont. Si une preuve amont est contaminée ou révoquée, le runtime propage la révocation et le nettoyage sur les actifs dérivés pour maintenir un état auditable et récupérable.
- **Maintenance sur tout le cycle de vie (pas de « Add Only »)** : les compétences sont des candidats versionnés à cycle de vie complet. RSIAgent mesure leur contribution réelle via les reçus `Application`, applique des plafonds de capacité par claim et par instance, limite le nombre de compétences actives par instantané `Prepare` et retire les actifs peu utiles selon leur utilité mesurée plutôt que leur ancienneté.

### 2. Pourquoi une chaîne d'évolution & des contre-exemples sont essentiels (Résumés ≠ Apprentissage)

En programmation longue durée et usage complexe d'outils, de simples résumés textuels perdent inévitablement les **tentatives annulées**, les **trajectoires négatives** et les **révisions intermédiaires absentes de `HEAD`**. RSIAgent impose un lignage évolutif exact :

- **Éditions atomiques bornées & chaîne d'états** : les candidats progressent selon `Proposed → Validated → AcceptancePassed → Approved → Canary → Active` (ainsi que `Retired / Rejected / Revoked`), conservant le diff exact, les annotations d'hypothèse par édition (`HS03`) et la justification de chaque révision au lieu d'écraser l'historique.
- **Contre-exemples de premier ordre** : toute proposition de compétence doit énoncer explicitement ses limites d'applicabilité et ses contre-exemples afin que les exécutions futures sachent *quand appliquer* et *quand ne pas appliquer* une méthode.
- **Récursion structurelle vs récursion effective** : modifier le mécanisme d'amélioration (**Récursion structurelle**) est suivi séparément de la preuve que le nouvel `Improver` produit des compétences successeures plus utiles à budget égal, sur des tâches de généralisation mises de côté (held-out) et sans régression sur les tâches déjà résolues (**Récursion effective**).

---

## Échelle d'autonomie (`B0–L5`)

Ces niveaux évaluent **qui contrôle les décisions d'amélioration et la profondeur évolutive**, et non l'intelligence brute du modèle de base :

| Niveau | Nom | Signification dans RSIAgent |
| --- | --- | --- |
| **B0** | Correction intra-tâche | Corrige uniquement la sortie courante — aucun candidat persistant inter-sessions |
| **L1** | Autonomie d'exécution | Applique des mises à jour durables prescrites par l'humain (compétences ou correctifs de politique) dans un cadre gouverné |
| **L2** | Autonomie stratégique | Choisit parmi les méthodes d'amélioration autorisées (`evo.strategy.v1` Improver) |
| **L3** | Acquisition d'expérience | Décide quoi apprendre ou pratiquer ensuite d'après les classes d'échec `Feedback` et l'état de l'apprenant |
| **L4** | Adaptation à l'environnement | S'ajuste continuellement à partir des reçus `Application` en quatre étapes (`Attached → Observed → VerifiedBenefit`) |
| **L5** | Méta-amélioration récursive | Fait évoluer **l'Improver lui-même** — la manière de raffiner, filtrer et accepter l'expérience — et transmet cette procédure aux générations suivantes |

---

## Principes d'ingénierie de l'évolution contrôlée

**Une boucle structurelle fermée, des preuves indépendantes de gain et un produit déployable en toute sécurité constituent trois jalons indépendants — aucun ne remplace les autres.**

1. **Un runtime, un plan de données à écrivain unique, isolation multi-hôtes**  
   Un écrivain unique sur répertoire partagé (`.max_connections(1)` + `WAL` + `synchronous=FULL` + fichier verrou) sérialise les écritures persistantes, accompagné d'un lecteur SQLite sûr en lecture seule pour l'inspection. L'accès est isolé par `namespace`, `actor` et cinq rôles explicites (`Agent` / `Host` / `Evaluator` / `Admin` / `Worker`).
2. **L'expérience doit prouver une utilité réelle en aval**  
   Le runtime distingue les reçus `Returned → Attached → Observed → VerifiedBenefit`, combine preuves positives et négatives avec contre-exemples conservés et rejette l'auto-évaluation du modèle comme preuve d'apprentissage.
3. **Les prédictions doivent affronter la réalité mise de côté (rejet anticipé autorisé, approbation anticipée interdite)**  
   Le replay historique et la simulation hors ligne ne servent qu'au préfiltrage borné. Un gain formel exige une évaluation indépendante sur ancres de protection fixes et tâches held-out rotatives avec échantillon minimal, plancher de gain, plafond de régression et ratio de coût complet.
4. **L'évolution ne contourne jamais la gouvernance**  
   Budgets racines, reprise de bail, approbation humaine et publication atomique encadrent chaque transition d'état. Les candidats sont limités au texte évolutif et au JSON `evo.strategy.v1` — jamais de code exécutable arbitraire, de publication automatique sans supervision ni d'appels de modèles payants hors budget.

---

## Feuille de route & jalons contrôlés

RSIAgent avance par jalons strictement conditionnés aux preuves sous le niveau de garantie `default_local_single_tenant` (les fonctionnalités multi-locataires entreprise sont hors périmètre actuel v1.0–v2.1) :

| Jalon / Tag | Phase | Statut | Périmètre & critère de sortie strict |
| --- | --- | --- | --- |
| **`rsia-v1.0-kernel`** | **A-0a** | **Publié (`97d4c050`, 4/4 CI distante au vert)** | Noyau d'évolution contrôlée Phase-1, migrations gelées `0001..0008`, `pending_recheck = 0`, 5 postes de capacité clôturés, `HS01–HS04 / HS07 / HS08`, `V121–V123.a/b/c`, `/healthz` & `/v1/health`, registre généré par machine + jalons CI de dérive et dérogations RustSec (`host_claims: none`, `R1: ci_isolated_single_author`). |
| **Certif. hôtes externes** | **A-0b** | Suivant (piste 2 semaines, non bloquant) | Vérification en direct d'hôtes externes (ex. Codex / Claude Code) avec épinglage version/binaire/capacités et expiration de dérive (`60d stale / 90d blocked`). |
| **Falsification de valeur** | **Gate 0** | Suivant (Go/No-Go strict avant Phase-2) | Test contrôlé sur modèles réels à budget égal (`Mem-Min` vs `No-Mem-Matched`, plafond strict `$450`) avec règles d'arrêt séquentielles pré-enregistrées avant d'engager Phase-2. |
| **`rsia-v2.0-memory`** | **A-1 / A-2** | Conditionné à Gate 0 | Substrat mémoire dynamique niveau par défaut (`0009`), `PrepareV2`, emplacement mémoire runtime, promotion de portée par clé naturelle, `rsia-checkpoint` et simulation déterministe sur 10k graines (DST). |
| **`rsia-v2.1-evolved`** | **A-3** | Conditionné à A-2 | Réévaluation par ablation leave-one-out expérience conditionnelle → compétence candidate et SLA formel de retour arrière (`POST /v1/formal/release.rollback`). |

---

## Base de recherche & références d'ingénierie

Ancré dans le **Plan normatif d'implémentation d'ingénierie RSIAgent v4.7**, ce dépôt développe une implémentation Rust clean-room indépendante inspirée des publications scientifiques et systèmes publics de référence suivants :

- **[Dream-RSI: Recursive Self-Improvement through Evolving Worlds](https://arxiv.org/pdf/2609.14858v1)** *(Article)*  
  [arXiv:2609.14858 · v1](https://arxiv.org/pdf/2609.14858v1) : inspire le découplage génération–exploration, le replay d'exploration historique, la simulation hors ligne (« dreaming ») et le filtrage de stratégies.  
  Institutions : Google, Google DeepMind, University of Maryland (UMD), University of Virginia (UVA) ; auteurs dont Tong Zheng, Zheng Zhang et al.

- **[The Last AI Built by Humans: Toward Genuine Recursive Self-Improvement](https://arxiv.org/pdf/2609.11873v2)** *(Article)*  
  [arXiv:2609.11873 · v2](https://arxiv.org/pdf/2609.11873v2) : inspire la taxonomie d'autonomie RSI B0–L5, l'acquisition d'expérience conditionnée à l'état de l'apprenant (L3) ainsi que l'héritage intergénérationnel et le méta-raffinement de la procédure d'amélioration (L5).  
  Institutions : Shanghai Jiao Tong University, Theseus Labs, Tsinghua University, ByteDance, ModelBest, Xiaohongshu, Shanghai AI Lab, Humanlaya, Agent-Native Research Lab, Frontis.AI ; auteurs dont Zhiyuan Liu, Bowen Zhou, Guoliang Li, Fan Wu et al.

- **[Memory Beyond Recall](https://arxiv.org/abs/2606.09483) & [Tencent-Hunyuan/Hy-Memory](https://github.com/Tencent-Hunyuan/Hy-Memory)** *(Article & système public de référence)*  
  [arXiv:2606.09483](https://arxiv.org/abs/2606.09483) (EMNLP 2026) et [Hy-Memory / MemHub](https://github.com/Tencent-Hunyuan/Hy-Memory) de Tencent Hunyuan : inspirent la séparation cognitive Système 1 / Système 2, le pipeline bicouche `Session Fact ↔ Reusable Experience` à provenance bidirectionnelle, la philosophie diff-chain d'évolution de versions pour les trajectoires de code et le modèle runtime local-first à écrivain unique multi-hôtes.

- **[Harness²](https://arxiv.org/abs/2610.14224v1) & [google-research/harness2](https://github.com/google-research/harness2/tree/1cfe254e8d25b15f37048c3730134686abe60335)** *(Article & système public de référence, commit figé `1cfe254e`, Apache-2.0)*  
  Inspire les mécanismes clean-room Phase-1 `HS01` (opt-in `development.probe_compose`), `HS02` (diversité bornée des propositions sœurs), `HS03` (annotations d'hypothèse par édition), `HS04` (liaisons provenance/incertitude sur `OptimizationHistory`), `HS07` (comptabilisation des troncatures de paramètres) et `HS08` (comptabilisation du budget racine en 4 étapes avec dénominateurs d'échec complets), vérifiés par `V121–V123` (`HS05` / `HS06` restent exclus en Phase-1). Les chiffres issus des articles/README amont et des démos sont strictement exclus des preuves et seuils de RSIAgent.

- **[RSI-Harness](https://github.com/CosmosMind-ai/RSI-Harness/tree/33c4f8dfac4359987f2e814e187de67c332498de)** (commit figé `33c4f8df`) & **[Microsoft SkillOpt](https://github.com/microsoft/SkillOpt/tree/79124b37e9a6371e13b753f8bcd7adb1e493ade1)** (commit figé `79124b37`)  
  Inspirent la gestion d'actifs versionnés, la distillation d'expériences historiques, l'attribution de trajectoires et le raffinement borné de compétences ; les runtimes amont ne sont pas transplantés tels quels et leurs benchmarks ne sont jamais revendiqués comme preuve d'effet pour ce dépôt.

---

## Parcours de vérification & limites de périmètre

Les **jalons progressifs G0–G5** et les **familles de scénarios de vérification V001–V123** avancent périmètre par périmètre : depuis les tâches de localisation de priorité de configuration de bout en bout, puis le replay historique, probe-compose & conformité de provenance (`V121–V123`), l'apprentissage par curriculum, les expériences contrôlées de méta-amélioration L5, la compatibilité multi-hôtes, la reprise sur panne et la sécurité de déploiement.

Ce dépôt constitue un **runtime et une surface contractuelle**, non une base d'entraînement de poids de modèles ni une reproduction officielle des articles ou dépôts cités. Nous remercions les chercheurs et contributeurs concernés.

**Présent dans l'arborescence actuelle (Stage A-0a / clôture du noyau `rsia-v1.0-kernel`) :**

- Crates du workspace `evo-core`, `evo-storage`, `evo-engine`, `evo-mcp`, `evo-http` et CLI `rsia` (`serve` / `mcp` / `manage` / `review`)
- Schéma SQLite Phase-1 gelé (`0001, 0002, 0004, 0005, 0006, 0007, 0008` ; pas de `0003`, pas de Phase-2 `0009`), persistance à écrivain unique, inspection SQLite lecture seule sécurisée, registre d'administration à source unique, jalons fail-closed d'horloge et de provenance de réparation (`§7.2.3`) et comptabilité de capacité close sur tous les scopes `CapacityItem` (zéro producteur factice)
- Mécanismes `Harness²` Phase-1 (`HS01` opt-in `development.probe_compose.{enable,disable}`, `HS02`, `HS03`, `HS04`, `HS07`, `HS08`) avec suites automatisées `V121`, `V122.a–g` et double piste Python + Rust `V123.a/b/c`
- `GET /healthz` sans effet de bord et `GET /v1/health` authentifié sans écriture avec vidange d'arrêt gracieuse
- Registre déterministe généré par machine (`governance/decisions.toml` + `scripts/gen_ledger.py` → `docs/generated-ledger.md` & `reports/generated-ledger.json`), `pending_recheck = 0`, `open_pr_records = 0`, ainsi que les jalons CI `ledger-drift-check` / `V123` / `check_rustsec_gate` / sommes de contrôle des migrations
- Chaîne d'outils figée, entrées de build verrouillées, registre de livraison non-Rust, provenance de licences des dépendances verrouillée (zéro copyleft) et garde-fous de licence projet vérifiés

**Explicitement non revendiqué (au 2026-12-18) :**

- Certification en direct d'hôtes externes (Codex / Claude Code ; les tranches externes `E06` et `E16.4` restent `blocked_or_waived` jusqu'au Stage A-0b ; `host_claims = "none (reference_host_structural_only)"`)
- Seconde acceptation humaine indépendante (`review_independence = "ci_isolated_single_author"`)
- Expériences en direct sur modèles payants, gains mesurés de récursion effective ou résultats empiriques Gate 0 / `E14` / `E15` (`effect = not_claimed` ; budget monétaire par défaut à `0`)
- Garanties multi-locataires entreprise (`guarantee_tier = "default_local_single_tenant"`) ou mémoire dynamique Phase-2 (`0009` / `PrepareV2` / `v2.0-memory`)
- Écrivains de production câblés pour `repair_template.register` / `direction_hint.register` (`400 management_operation_not_wired`), `HS05` / `HS06` (exclus en Phase-1), ou approbation/canari/`Active` en production appuyés sur une évaluation non productive

---

## Licence

RSIAgent est mis à disposition sous licence source-available non commerciale adaptée à la recherche et à la communauté (`source_available_personal_noncommercial_free`). Le fichier racine [`LICENSE`](LICENSE) régit l'ensemble des droits : l'apprentissage personnel, la recherche académique et scientifique, l'enseignement, l'évaluation comparative et l'évaluation technique interne non commerciale (par des particuliers, universités, instituts de recherche, organismes à but non lucratif ou équipes d'ingénierie) sont gratuits ; le fork open-source, les artefacts de reproduction académique et le partage communautaire non commercial de modifications sont autorisés sous réserve de conserver la mention de copyright d'origine et [`LICENSE`](LICENSE) ; le déploiement de RSIAgent en production commerciale, sa fourniture en tant que service cloud/SaaS payant ou managé, ou son intégration/distribution dans des produits commerciaux ou services générateurs de revenus requièrent l'autorisation écrite préalable d'Acosmi ([fushihua@acosmi.com](mailto:fushihua@acosmi.com), [https://acosmi.com](https://acosmi.com)). Les licences et mentions tierces restent applicables aux composants correspondants. Les crates du workspace demeurent non publiés.
