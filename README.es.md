<p align="center">
  <img src="docs/assets/rsia-banner.jpg" alt="RSIAgent" width="100%">
</p>

<h1 align="center">RSIAgent</h1>

<p align="center">
  <b>Entorno de ejecución controlada de automejora recursiva para agentes LLM multidominio</b><br>
  No solo hacerse más fuerte — mejorar <b>cómo</b> hacerse más fuerte.
</p>

<p align="center">
  <a href="#instalación-rápida-y-primeros-pasos"><img src="https://img.shields.io/badge/instalaci%C3%B3n-One--URL%20Agent%20Skill-f28c45?style=flat-square" alt="One-URL Agent Install Skill"></a>
  <a href="#hoja-de-ruta-y-compuertas-por-fases"><img src="https://img.shields.io/badge/versi%C3%B3n-rsia--v1.0--kernel-149954?style=flat-square" alt="Versión"></a>
  <a href="#arquitectura-central-cognición-de-doble-bucle-y-evolución-controlada"><img src="https://img.shields.io/badge/arquitectura-RSI%20doble%20bucle-007ec6?style=flat-square" alt="Arquitectura"></a>
  <a href="#pipeline-bicapa-de-hechos--activos-y-cadena-de-evolución-de-versiones"><img src="https://img.shields.io/badge/plano%20de%20datos-hechos%20%E2%86%94%20activos-00897b?style=flat-square" alt="Pipeline bicapa"></a>
  <a href="#escala-de-autonomía-b0l5"><img src="https://img.shields.io/badge/autonom%C3%ADa-escala%20B0--L5-2e7d32?style=flat-square" alt="Escala de autonomía B0-L5"></a>
  <a href="docs/generated-ledger.md"><img src="https://img.shields.io/badge/registro-verificado%20por%20m%C3%A1quina-e65100?style=flat-square" alt="Registro verificado por máquina"></a>
  <a href="https://acosmi.com"><img src="https://img.shields.io/badge/sitio%20web-Acosmi-0052d9?style=flat-square" alt="Sitio web"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licencia-Source--Available%20(Non--Commercial)-4c6ef5?style=flat-square" alt="Licencia"></a>
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a> ·
  <b>Español</b> ·
  <a href="README.pt.md">Português</a> ·
  <a href="README.ru.md">Русский</a>
</p>

**RSIAgent** es un entorno de ejecución independiente en **Rust** para la automejora recursiva controlada (Controlled Recursive Self-Improvement Runtime). Desacopla **la ejecución de tareas en línea** de **la gobernanza fuera de línea de la autoevolución**: asistentes de código, agentes de propósito general y hosts de confianza (como Claude Code, Cursor, Codex, Antigravity, OpenCode y agentes de negocio propios) se conectan mediante **stdio MCP, HTTP local y CLI** a un runtime unificado local-first de escritor único (`Prepare → Feedback → Proposal → Evaluation → Release → Application`). Bajo estrictos límites de roles, presupuestos raíz y compuertas de aceptación independientes, la experiencia se convierte en mejoras duraderas y heredables tanto para **habilidades de tarea (`Skill`)** como para **la propia meta-estrategia de mejora (`Improver`)**. **Concéntrate en tu lógica de negocio — sin reconstruir infraestructura de automejora para cada escenario.**

> **Lanzamiento actual (2026-12-18):** la etiqueta Stage A-0a [`rsia-v1.0-kernel`](https://github.com/acosmi/RSIAgent/releases/tag/rsia-v1.0-kernel) (`97d4c050`) se ha publicado con **4/4 flujos remotos de GitHub Actions CI en verde** (`Rust CI`, `Dependency audit`, `Non-Rust delivery`, `Offline build kit`), conforme al plan normativo **v4.7** (`6e0ef9e3...`). Registros verificados por máquina: [docs/generated-ledger.md](docs/generated-ledger.md) · [reports/generated-ledger.json](reports/generated-ledger.json).  
> **Límites explícitos:** `guarantee_tier: default_local_single_tenant` · `host_claims: none (reference_host_structural_only)` · `review_independence: ci_isolated_single_author` · `effect: not_claimed`. El cierre del núcleo no implica certificación de hosts externos en vivo (Stage A-0b), ganancias medidas con modelos de pago (Gate 0 / E14–E15) ni memoria dinámica de Fase 2 (`v2.0-memory`).

---

## Instalación rápida y primeros pasos

### 1. Instalación por agente en una sola URL (Recomendada — Configuración integral)

Entrega esta única URL a tu agente de código (**Antigravity, Claude Code, Cursor, Codex, OpenCode**) para ejecutar toda la configuración automáticamente (comprobación previa, toolchain fijada `1.98.1`, compilación `--locked` desde `rsia-v1.0-kernel`, directorio de datos `0700`, configuración stdio MCP o demonio HTTP local y verificación en vivo):

```text
https://raw.githubusercontent.com/acosmi/RSIAgent/main/skills/install-rsiagent/SKILL.md
```

- Copia local del repositorio: [skills/install-rsiagent/SKILL.md](skills/install-rsiagent/SKILL.md) (Linux / macOS; incluye opciones de espejo `rsproxy.cn` para Rustup + Cargo sparse en China continental y soporte de espejo personalizado `RSIA_REPO_URL` con verificación exacta de commit).

### 2. Instalación rápida manual (Linux / macOS)

```bash
git clone https://github.com/acosmi/RSIAgent.git && cd RSIAgent
git checkout --detach rsia-v1.0-kernel
cargo build --release --locked -p rsia
install -d -m 0755 ~/.local/bin && install -m 0755 target/release/rsia ~/.local/bin/rsia
install -d -m 0700 ~/.local/share/rsiagent
```

Conecta mediante **stdio MCP** (usa la propia cuota de modelo de tu agente host, `$0` en costos externos de API):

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

### 3. Puntos de entrada CLI y servicio

La CLI (`apps/rsia`) separa estrictamente las superficies de herramientas de agente de las operaciones autenticadas de gestión y revisión (el arranque por defecto utiliza `model_id = "disabled"` y capacidades `ToolOnly`; sin tokens HTTP configurados, `GET /healthz` en loopback devuelve `200 {"status":"ok"}`, mientras que `/v1/health` y todas las rutas sensibles `/v1/*` fallan en modo cerrado con `503 authentication_not_configured`). Dado que tanto `rsia mcp` como `rsia serve` adquieren un bloqueo exclusivo del sistema operativo (`.rsia.lock`) sobre el directorio `--data`, nunca ejecutes ambos simultáneamente sobre el mismo directorio:

- `rsia mcp` — expone las cuatro herramientas MCP de agente (`evo_prepare`, `evo_feedback`, `evo_propose`, `evo_inspect`) por **stdio** (`transport-io`) con identidad Agent fija al arranque (`--namespace` por defecto `default`, `--actor` por defecto `stdio-agent`; no acepta tokens de autenticación).
- `rsia serve` — sirve la API HTTP local autenticada (`/v1/tools/*`, `/v1/host/*`, `/v1/manage/*`) y las sondas estándar de salud (`--bind` por defecto `127.0.0.1:7788`, `--namespace` por defecto `default`; pasa siempre una ruta dentro de un directorio dedicado `0700` en lugar de un nombre de archivo suelto; lee hasta 4 variables de entorno de tokens de rol distintos entre sí: `RSIA_HTTP_TOKEN`, `RSIA_HOST_TOKEN`, `RSIA_ADMIN_TOKEN`, `RSIA_EVALUATOR_TOKEN`, cada uno de `16..=4096` bytes):
  - `GET /healthz` — comprobación de actividad sin autenticación ni efectos secundarios, estrictamente fail-closed a pares loopback (`403` en caso contrario; ignora cabeceras de reenvío; devuelve `503 shutting_down` durante el vaciado ordenado por `SIGINT`/`SIGTERM`).
  - `GET /v1/health` — endpoint de estado autenticado (`Agent | Host | Admin | Evaluator`) y de solo lectura que devuelve `version`, `git_sha`, los 7 `schema_digests` congelados, `guarantee_tier`, `capability_level`, `host_claims`, `bank_epoch_id` y `enabled_capabilities`.
- `rsia manage <operation>` — envía o inspecciona trabajos autenticados de gestión y evolución (`--url` por defecto `http://127.0.0.1:7788`; lee `RSIA_MANAGEMENT_TOKEN` del entorno; soporta `--request-file` y `--job-id`).
- `rsia review --kind <typed_candidate|stage_fact|formal_report> --id <id> [--detail metadata|exact]` — inspecciona candidatos almacenados, hechos de etapa e informes formales mediante la ruta autenticada de solo lectura `Role::Admin` (lee `RSIA_MANAGEMENT_TOKEN`, coincidente con `RSIA_ADMIN_TOKEN`).

### 4. Bucle host objetivo de 7 pasos

1. **Iniciar el runtime** — ejecutar RSIAgent por stdio MCP (`rsia mcp`) o HTTP local (`rsia serve`) y verificar disponibilidad mediante handshake MCP o `/healthz` y `/v1/health`.  
2. **Prepare** — enviar objetivo de tarea + capacidades del host → recibir una instantánea de habilidades activas fijada por versión.  
3. **Ejecutar la tarea** — ejecutar la tarea dentro de tu agente host sin bloqueo del flujo evolutivo.  
4. **Feedback** — informar el resultado y la clase de fallo (razonamiento, conocimiento del dominio, uso de herramientas, etc.).  
5. **Proposal** — los fallos aprendibles generan candidatos acotados con evidencia, límites de aplicabilidad y contraejemplos.  
6. **Evaluate & Release** — aceptación independiente por `Evaluator` → `Approved` → `Canary` → `Active`.  
7. **Recibos de aplicación** — las ejecuciones posteriores registran `Returned → Attached → Observed → VerifiedBenefit`.

### 5. Estructura del repositorio

```text
apps/rsia           Entrada CLI y demonio (serve / mcp / manage / review)
crates/evo-core     Contratos de dominio puros, permisos por rol, máquinas de estado y reglas de aceptación
crates/evo-storage  Persistencia de escritor único (migraciones congeladas 0001..0008), inspección solo lectura, linaje y presupuesto
crates/evo-engine   Trabajos de mejora controlada, evaluación por replay, probe-compose (HS01-04/08) y evolución de candidatos
crates/evo-mcp      Adaptador stdio MCP (herramientas de agente aisladas de las superficies de gestión)
crates/evo-http     Servicio HTTP local autenticado (/v1/*, /healthz, /v1/health)
skills/             Skill de instalación y configuración por agente en una URL (skills/install-rsiagent/SKILL.md)
governance/         Tabla de adjudicación humana (decisions.toml) que impulsa la generación determinista del registro
reports/            Índice derivado de alcance soportado (support-scope.json) y registro de máquina (generated-ledger.json)
scripts/            Verificadores CI y de deriva (gen_ledger.py, check_harness2_v123.py, check_rustsec_gate.py, check_support_scope.py, check_build_inputs.py)
docs/               Registro generado por máquina (generated-ledger.md), registro de implementación y registros de dependencias
```

---

## Arquitectura central: cognición de doble bucle y evolución controlada

Hoy en día, la «mejora de agentes» suele limitarse a prompts de reflexión improvisados o a bibliotecas de habilidades que solo crecen (`Add only`), disparando la latencia e inyectando instrucciones ruidosas o contradictorias (deriva de biblioteca). Inspirado en arquitecturas cognitivas de doble proceso (**Sistema 1 ejecución rápida + Sistema 2 evolución lenta**), RSIAgent divide la ejecución y la evolución recursiva en dos bucles con límites de latencia y autoridad diferenciados:

```text
Agentes de tareas externos / Clientes multi-host (Claude Code / Cursor / Codex / Antigravity / Custom Agents)
        │  stdio MCP · HTTP (/v1/*, /healthz, /v1/health) · CLI
        ▼
┌──────────────────────────────────────────────────────────────────────┐
│ RSIAgent Runtime (Rust) — Un runtime · Plano SQLite escritor único   │
│                                                                      │
│  [Sistema 1 · Bucle rápido en línea]  Prepare ──► Ejecución          │
│                                       ──► Feedback y 4 recibos       │
│                                           (cero bloqueo evolutivo)   │
│                                              │                       │
│                                              ▼ Evidencia no fiable   │
│  [Sistema 2 · Bucle lento offline]    Atribución de fallos           │
│                                       ──► Replay / Probe-Compose     │
│                                       ──► Propuestas y contraej.     │
│                                       ──► Aceptación Evaluator       │
│                                       ──► Aprobación / Canary / Act. │
└──────────────────────────────────────────────────────────────────────┘
```

| Dimensión | Sistema 1: bucle de ejecución en línea (ruta rápida) | Sistema 2: bucle de evolución recursiva controlada (ruta lenta) |
| --- | --- | --- |
| **Responsabilidad** | Ensamblar una instantánea acotada de habilidades activas según objetivo + capacidades del host y registrar trazas literales | Identificar fallos aprendibles a partir de trazas acumuladas; generar, reproducir, explorar con probe-compose (apagado por defecto), filtrar y evaluar candidatos fuera de línea |
| **Sobrecarga de modelo** | Cero llamadas LLM adicionales por defecto (ensamblado `ToolOnly`); nunca bloquea la ruta crítica del host | Planificación asíncrona estrictamente acotada por presupuestos raíz (`Budget`), denominadores de fallo completos y arrendamientos recuperables |
| **Objetos objetivo** | Instantánea activa congelada de solo lectura + hechos de etapa y recibos de solo adición | **Skill** versionada (método de tarea) e **Improver** (JSON de meta-estrategia de mejora `evo.strategy.v1`) |
| **Límite de seguridad** | Las entradas externas y trazas se tratan estrictamente como **datos no fiables**, nunca como instrucciones ejecutables ni autoautorización | Aceptación independiente de `Evaluator` + aprobación humana / canario / publicación atómica; los candidatos nunca se autoaprueban |

---

## Pipeline bicapa de hechos ↔ activos y cadena de evolución de versiones

Basándose en diseños de memoria de larga duración para productividad e ingeniería de software, RSIAgent evita almacenar resúmenes vagos o acumulaciones sin depurar. Cada traza alimenta un **pipeline bicapa con procedencia bidireccional** y una **cadena de evolución de versiones**:

### 1. Hechos de etapa literales ↔ Activos evolutivos con umbral estricto

| Capa | Qué registra | Política de admisión | Contrato estructural y de gobernanza |
| --- | --- | --- | --- |
| **Capa de hechos (`StageFact` y recibos)** | Qué ocurrió realmente en la ejecución: objetivo, traza de herramientas, clase de éxito/fallo, cobertura de truncado de parámetros (`HS07`) y recibos de aplicación en 4 etapas | **Retención literal sin umbral** (registros inmutables de solo adición) | Rastrea `Returned → Attached → Observed → VerifiedBenefit`; preserva resultados tanto positivos como negativos |
| **Capa de activos (`Skill` e `Improver`)** | Enfoques reutilizables para futuras tareas (**Skill**) y meta-estrategias para futuros refinamientos (**Improver**) | **Admisión condicionada de alto umbral** (debe superar controles de contraejemplos y evaluación independiente) | **Skill**: habilidad textual acotada (evidencia + límite de aplicabilidad + contraejemplo)<br>**Improver**: JSON de estrategia evolutiva (`evo.strategy.v1`) que gobierna cómo se refina, filtra y acepta la experiencia |

- **Procedencia bidireccional y revocación en cascada**: cada candidato derivado (`Skill` o `Improver`) y observación del historial de optimización (`HS04`) se vincula criptográfica y relacionalmente con sus hechos de etapa e IDs de evidencia aguas arriba. Si una evidencia aguas arriba resulta contaminada o revocada, el runtime ejecuta revocación y limpieza en cascada sobre los activos derivados para mantener un estado auditable y recuperable.
- **Mantenimiento de ciclo de vida completo (no «Add Only»)**: las habilidades son candidatos versionados con ciclo de vida completo. RSIAgent rastrea la contribución real mediante recibos `Application`, aplica límites de capacidad por claim e instancia, acota las habilidades activas por instantánea `Prepare` y retira activos de baja utilidad según utilidad medida en lugar de antigüedad.

### 2. Por qué importan la cadena de evolución y los contraejemplos (Resúmenes ≠ Aprendizaje)

En programación de largo horizonte y uso complejo de herramientas, los resúmenes textuales pierden inevitablemente **intentos revertidos**, **trayectorias negativas** y **revisiones intermedias ya ausentes en `HEAD`**. RSIAgent impone un linaje evolutivo exacto:

- **Ediciones atómicas acotadas y cadena de estados**: los candidatos avanzan por `Proposed → Validated → AcceptancePassed → Approved → Canary → Active` (además de `Retired / Rejected / Revoked`), preservando el diff exacto, anotaciones de hipótesis por edición (`HS03`) y la justificación de cada revisión sin sobrescribir la historia.
- **Contraejemplos de primera clase**: toda propuesta de habilidad debe indicar límites explícitos de aplicabilidad y contraejemplos para que las ejecuciones futuras sepan *cuándo aplicar* y *cuándo no aplicar* un método.
- **Recursión estructural frente a recursión efectiva**: modificar el mecanismo de mejora (**Recursión estructural**) se rastrea por separado de demostrar que el nuevo `Improver` produce habilidades sucesoras de mayor utilidad con el mismo presupuesto, en tareas de generalización reservadas (held-out) y sin regresiones en trabajos ya resueltos (**Recursión efectiva**).

---

## Escala de autonomía (`B0–L5`)

Estos niveles miden **quién controla las decisiones de mejora y la profundidad evolutiva**, no el cociente bruto del modelo base:

| Nivel | Nombre | Significado en RSIAgent |
| --- | --- | --- |
| **B0** | Corrección intra-tarea | Corrige solo la salida actual — sin candidato persistente entre sesiones |
| **L1** | Autonomía de ejecución | Aplica actualizaciones duraderas prescritas por humanos (habilidades o parches de política) dentro de límites gobernados |
| **L2** | Autonomía estratégica | Elige entre métodos de mejora permitidos (`evo.strategy.v1` Improver) |
| **L3** | Adquisición de experiencia | Decide qué aprender o practicar a continuación según clases de fallo de `Feedback` y estado del aprendiz |
| **L4** | Adaptación al entorno | Se ajusta de forma continua a partir de recibos `Application` de cuatro etapas (`Attached → Observed → VerifiedBenefit`) |
| **L5** | Meta-mejora recursiva | Hace evolucionar al **propio Improver** — cómo se refina, filtra y acepta la experiencia — y hereda ese procedimiento en generaciones posteriores |

---

## Principios de ingeniería de la evolución controlada

**Un bucle estructural cerrado, evidencia independiente de beneficio y un producto desplegable con seguridad son tres compuertas independientes — ninguna sustituye a las demás.**

1. **Un runtime, plano de datos de escritor único, aislamiento multi-host**  
   Un escritor único en directorio compartido (`.max_connections(1)` + `WAL` + `synchronous=FULL` + archivo de bloqueo) serializa las mutaciones persistentes, acompañado de un lector SQLite seguro de solo lectura para inspección. El acceso se aísla por `namespace`, `actor` y cinco roles explícitos (`Agent` / `Host` / `Evaluator` / `Admin` / `Worker`).
2. **La experiencia debe demostrar utilidad real aguas abajo**  
   El runtime distingue los recibos `Returned → Attached → Observed → VerifiedBenefit`, combina evidencia positiva y negativa con contraejemplos preservados y rechaza los autoinformes del modelo como prueba de aprendizaje.
3. **Las predicciones deben afrontar la realidad reservada (rechazo temprano permitido, aprobación temprana prohibida)**  
   El replay histórico y la simulación fuera de línea sirven solo para cribado acotado de candidatos. El beneficio formal requiere evaluación independiente sobre anclas de protección fijas y tareas held-out rotativas bajo restricciones de muestra mínima, piso de ganancia, tope de regresión y relación de coste completo.
4. **La evolución nunca elude la gobernanza**  
   Presupuestos raíz, recuperación de arrendamientos, aprobación humana y liberación atómica rigen cada transición de estado. Los candidatos se restringen a texto evolutivo y JSON `evo.strategy.v1` — nunca código ejecutable arbitrario, publicación automática sin supervisión ni llamadas a modelos de pago fuera de presupuesto.

---

## Hoja de ruta y compuertas por fases

RSIAgent avanza por hitos estrictamente sujetos a evidencia bajo el nivel de garantía `default_local_single_tenant` (las funciones empresariales multi-tenant quedan fuera del alcance actual v1.0–v2.1):

| Hito / Etiqueta | Fase | Estado | Alcance y compuerta estricta |
| --- | --- | --- | --- |
| **`rsia-v1.0-kernel`** | **A-0a** | **Publicado (`97d4c050`, 4/4 CI remota en verde)** | Núcleo de evolución controlada Fase-1, migraciones congeladas `0001..0008`, `pending_recheck = 0`, 5 elementos de capacidad cerrados, `HS01–HS04 / HS07 / HS08`, `V121–V123.a/b/c`, `/healthz` y `/v1/health`, registro generado por máquina + compuertas CI de deriva y exenciones RustSec (`host_claims: none`, `R1: ci_isolated_single_author`). |
| **Certif. hosts externos** | **A-0b** | Siguiente (pista de 2 semanas, no bloqueante) | Verificación en vivo de hosts externos (p. ej., Codex / Claude Code) con fijación de versión/binario/capacidades y caducidad por deriva (`60d stale / 90d blocked`). |
| **Falsificación de valor** | **Gate 0** | Siguiente (Go/No-Go estricto antes de Fase 2) | Prueba controlada con modelos reales e igual presupuesto (`Mem-Min` vs `No-Mem-Matched`, límite estricto `$450`) con reglas secuenciales de parada pre-registradas antes de iniciar la Fase 2. |
| **`rsia-v2.0-memory`** | **A-1 / A-2** | Condicionado a Gate 0 | Sustrato de memoria dinámica de nivel predeterminado (`0009`), `PrepareV2`, ranura de memoria en tiempo de ejecución, promoción de ámbito por clave natural, `rsia-checkpoint` y simulación determinista con 10k semillas (DST). |
| **`rsia-v2.1-evolved`** | **A-3** | Condicionado a A-2 | Reevaluación por ablación leave-one-out de experiencia condicional → habilidad candidata y SLA formal de reversión (`POST /v1/formal/release.rollback`). |

---

## Base de investigación y referencias de ingeniería

Fundamentado en el **Plan normativo de implementación de ingeniería RSIAgent v4.7**, este repositorio desarrolla una implementación independiente clean-room en Rust inspirada en los siguientes artículos científicos y sistemas públicos de referencia:

- **[Dream-RSI: Recursive Self-Improvement through Evolving Worlds](https://arxiv.org/pdf/2609.14858v1)** *(Artículo)*  
  [arXiv:2609.14858 · v1](https://arxiv.org/pdf/2609.14858v1): inspira el desacoplamiento generación–exploración, el replay de exploración histórica, la simulación fuera de línea («dreaming») y el filtrado de estrategias.  
  Instituciones: Google, Google DeepMind, University of Maryland (UMD), University of Virginia (UVA); autores incluyendo Tong Zheng, Zheng Zhang et al.

- **[The Last AI Built by Humans: Toward Genuine Recursive Self-Improvement](https://arxiv.org/pdf/2609.11873v2)** *(Artículo)*  
  [arXiv:2609.11873 · v2](https://arxiv.org/pdf/2609.11873v2): inspira la taxonomía de autonomía RSI B0–L5, la adquisición de experiencia condicionada al estado del aprendiz (L3) y la herencia intergeneracional y meta-refinamiento del procedimiento de mejora (L5).  
  Instituciones: Shanghai Jiao Tong University, Theseus Labs, Tsinghua University, ByteDance, ModelBest, Xiaohongshu, Shanghai AI Lab, Humanlaya, Agent-Native Research Lab, Frontis.AI; autores incluyendo Zhiyuan Liu, Bowen Zhou, Guoliang Li, Fan Wu et al.

- **[Memory Beyond Recall](https://arxiv.org/abs/2606.09483) & [Tencent-Hunyuan/Hy-Memory](https://github.com/Tencent-Hunyuan/Hy-Memory)** *(Artículo y sistema público de referencia)*  
  [arXiv:2606.09483](https://arxiv.org/abs/2606.09483) (EMNLP 2026) y [Hy-Memory / MemHub](https://github.com/Tencent-Hunyuan/Hy-Memory) de Tencent Hunyuan: inspiran la división cognitiva Sistema 1 / Sistema 2, el pipeline bicapa `Session Fact ↔ Reusable Experience` con procedencia bidireccional, la filosofía diff-chain de evolución de versiones para trayectorias de código y el modelo runtime local-first de escritor único multi-host.

- **[Harness²](https://arxiv.org/abs/2610.14224v1) & [google-research/harness2](https://github.com/google-research/harness2/tree/1cfe254e8d25b15f37048c3730134686abe60335)** *(Artículo y sistema público de referencia, commit fijado `1cfe254e`, Apache-2.0)*  
  Inspira los mecanismos clean-room de Fase 1 `HS01` (opt-in `development.probe_compose`), `HS02` (diversidad acotada de propuestas hermanas), `HS03` (anotaciones de hipótesis por edición), `HS04` (vínculos de procedencia/incertidumbre en `OptimizationHistory`), `HS07` (contabilidad de truncado de parámetros) y `HS08` (contabilidad de presupuesto raíz en 4 etapas con denominadores completos de fallo), verificados por `V121–V123` (`HS05` / `HS06` permanecen excluidos en Fase 1). Las cifras de artículos/README externos y demos quedan estrictamente excluidas de las evidencias y umbrales de RSIAgent.

- **[RSI-Harness](https://github.com/CosmosMind-ai/RSI-Harness/tree/33c4f8dfac4359987f2e814e187de67c332498de)** (commit fijado `33c4f8df`) & **[Microsoft SkillOpt](https://github.com/microsoft/SkillOpt/tree/79124b37e9a6371e13b753f8bcd7adb1e493ade1)** (commit fijado `79124b37`)  
  Inspiran la gestión versionada de activos, la destilación de experiencia histórica, la atribución de trayectorias y el refinamiento acotado de habilidades; los runtimes externos no se trasplantan en bloque ni sus benchmarks se presentan como prueba de eficacia para este repositorio.

---

## Ruta de verificación y límites de alcance

Las **compuertas escalonadas G0–G5** y las **familias de escenarios de verificación V001–V123** avanzan ámbito por ámbito: desde tareas de localización de prioridad de configuración de extremo a extremo, pasando por replay histórico, probe-compose y cumplimiento de procedencia (`V121–V123`), aprendizaje curricular, experimentos controlados de meta-mejora L5, compatibilidad multi-host, recuperación ante fallos y seguridad de despliegue.

Este repositorio es un **entorno de ejecución y superficie de contratos**, no una base de entrenamiento de pesos de modelos ni una reproducción oficial de los artículos o repositorios citados. Agradecemos a los investigadores y colaboradores de la comunidad.

**Presente en este árbol (Stage A-0a / cierre del núcleo `rsia-v1.0-kernel`):**

- Crates del workspace `evo-core`, `evo-storage`, `evo-engine`, `evo-mcp`, `evo-http` y CLI `rsia` (`serve` / `mcp` / `manage` / `review`)
- Esquema SQLite Fase-1 congelado (`0001, 0002, 0004, 0005, 0006, 0007, 0008`; sin `0003`, sin Fase-2 `0009`), persistencia de escritor único, inspección SQLite de solo lectura segura, registro de gestión de fuente única, compuertas fail-closed de reloj y procedencia de reparación (`§7.2.3`) y contabilidad de capacidad cerrada en todos los ámbitos `CapacityItem` (cero productores ficticios)
- Mecanismos `Harness²` de Fase 1 (`HS01` opt-in `development.probe_compose.{enable,disable}`, `HS02`, `HS03`, `HS04`, `HS07`, `HS08`) con suites automatizadas `V121`, `V122.a–g` y doble vía Python + Rust `V123.a/b/c`
- `GET /healthz` sin efectos secundarios y `GET /v1/health` autenticado sin escrituras con drenaje ordenado de apagado
- Registro determinista generado por máquina (`governance/decisions.toml` + `scripts/gen_ledger.py` → `docs/generated-ledger.md` y `reports/generated-ledger.json`), `pending_recheck = 0`, `open_pr_records = 0`, junto con las compuertas CI `ledger-drift-check` / `V123` / `check_rustsec_gate` / sumas de verificación de migraciones
- Toolchain fijada, entradas de compilación bloqueadas, registro de entregas no-Rust, procedencia bloqueada de licencias de dependencias (cero copyleft) y verificadores revisados de licencia del proyecto

**Explícitamente no reclamado (a 2026-12-18):**

- Certificación en vivo de hosts externos (Codex / Claude Code; las porciones externas `E06` y `E16.4` siguen en `blocked_or_waived` hasta Stage A-0b; `host_claims = "none (reference_host_structural_only)"`)
- Segunda aceptación humana independiente (`review_independence = "ci_isolated_single_author"`)
- Experimentos en vivo con modelos de pago, ganancias medidas de recursión efectiva o resultados empíricos de Gate 0 / `E14` / `E15` (`effect = not_claimed`; el presupuesto monetario predeterminado es `0`)
- Garantías empresariales multi-tenant (`guarantee_tier = "default_local_single_tenant"`) o capacidades de memoria dinámica Fase-2 (`0009` / `PrepareV2` / `v2.0-memory`)
- Escritores de producción conectados para `repair_template.register` / `direction_hint.register` (`400 management_operation_not_wired`), `HS05` / `HS06` (excluidos en Fase 1), o aprobación/canario/`Active` en producción respaldados por evaluaciones no productivas

---

## Licencia

RSIAgent está disponible con código fuente visible bajo una licencia no comercial orientada a la investigación y la comunidad (`source_available_personal_noncommercial_free`). El archivo raíz [`LICENSE`](LICENSE) rige todas las concesiones: el aprendizaje personal, la investigación académica y científica, el uso educativo, el benchmarking y la evaluación técnica interna no comercial (por individuos, universidades, centros de investigación, entidades sin fines de lucro o equipos de ingeniería) son gratuitos; se permiten forks de código abierto, artefactos de reproducción académica y el intercambio comunitario no comercial de modificaciones siempre que se conserven el aviso de derechos de autor original y [`LICENSE`](LICENSE); desplegar RSIAgent en operaciones comerciales de producción, ofrecerlo como servicio cloud/SaaS de pago o administrado, o integrarlo/distribuirlo en productos comerciales o servicios que generen ingresos requiere autorización previa por escrito de Acosmi ([fushihua@acosmi.com](mailto:fushihua@acosmi.com), [https://acosmi.com](https://acosmi.com)). Las licencias y avisos de terceros siguen siendo aplicables a su material correspondiente. Los crates del workspace permanecen sin publicar.
