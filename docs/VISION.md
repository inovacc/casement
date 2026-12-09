# Casement — Visión de producto y arquitectura

> Documento: `docs/VISION.md` · **Versión 2** · Corte de información: **27 de noviembre de 2026**  
> Estado: propuesta consolidada para revisión del operador; no sustituye ADRs ni la especificación de Lumi.  
> Horizonte: mayo de 2027 (6 meses) y mayo de 2028 (18 meses).  
> Audiencia: propietario, ingeniería, agentes de implementación y revisores de seguridad.

## 0. Cómo leer esta visión

Esta visión toma como fuente el estado entregado por el operador el 27/11/2026, incluidos los ADRs, el descubrimiento web autónomo y CARE, y la segunda entrega con el texto íntegro de `docs/BACKLOG.md` rev 065 (2026-11-27T20:02:55Z) y las 10 filas de `docs/BUGS.md`. **Se leyeron esas fuentes textuales y VISION v1; no se inspeccionaron el checkout, los binarios, las capturas de la mano de escritorio ni los tests originales.** Las observaciones de ejecución citadas son las reportadas por las fuentes, no pruebas realizadas en esta revisión. Por ello:

- **Actual declarado:** el operador informa que existe, funciona o está decidido. No equivale a una verificación técnica independiente.
- **Decisión vigente:** restricción o ADR reportado como aceptado; la implementación efectiva debe verificarse.
- **Propuesto:** arquitectura, criterio, prioridad, métrica o fecha sugeridos por esta visión; requieren ratificación.
- **Pendiente:** existe una brecha, una decisión abierta o evidencia insuficiente.
- **Construido / observado / cerrado en fuente:** tres estados distintos; una corrección observada parcialmente no certifica todos sus criterios. Cierre documental no implica aceptación verde del operador.

Precedencia: la especificación compartida de Lumi gobierna sus interfaces e invariantes; los ADRs aceptados gobiernan la arquitectura de Casement. Este documento alinea producto y entregas, no cambia ninguno de ellos por sí solo. Una discrepancia debe abrir una revisión formal. Las fechas son horizontes de planificación, no compromisos de capacidad. Se conserva la nomenclatura de dominios del estado recibido.

## 1. Resumen ejecutivo

Casement es un espacio de trabajo de escritorio para Windows que transforma plataformas web en aplicaciones instaladas y aisladas dentro de una sola ventana, con Lumi como asistente contextual. Nace de la unificación de tres aplicaciones anteriores que duplicaban infraestructura de navegador: una de empleo, una de navegación e inteligencia de sitios y una de redes sociales y trabajo editorial. Su usuario inicial es el operador, que trabaja con cuentas y datos reales. Casement no está en alfa ni beta y no pretende abrir todavía una distribución general.

La apuesta de producto no es construir otro navegador ni un chat que controle arbitrariamente páginas. Es convertir el trabajo cotidiano en capacidades fiables, reutilizables y auditables, conservando las interfaces oficiales como primera vía de interacción. Lumi interpreta objetivos; la aplicación verifica, calcula, ejecuta y conserva las evidencias. El shell es compartido; cada dominio tiene sus propios contratos, runtime y datos. Los perfiles de navegador son independientes y el cofre protege las credenciales. Ninguna publicación, pago, envío o eliminación debe ocurrir sin confirmación humana.

La revisión 065 contiene 86 filas numeradas (B-09 y B-12 no existen) y diez bugs nominales; todos tienen dueño en §9. B-20 queda cerrado por causa externa. La mano de escritorio registró seis interacciones el 27/11 (marcas por clase A4/B3/C1/D2; una interacción puede llevar varias), baseline de autonomía sin denominador todavía. Agilize es la prioridad operativa explícita previa a la expansión B-82–B-85. El principal déficit actual es la discontinuidad entre una intención y una capacidad ejecutable: ante un hueco en el conocimiento de una página, Lumi puede detenerse y requerir que un agente externo diagnostique el DOM. A ello se suman problemas de cofre, conformidad con la especificación, trazabilidad de turnos, rendimiento y acceso a Google. Resolver estas brechas tiene prioridad sobre multiplicar plugins o agentes. El motor de descubrimiento web permite que Lumi inspeccione, aprenda y verifique dentro de límites explícitos; CARE amplía ese aprendizaje hacia la reconstrucción verificable de comportamientos y protocolos, compartida con el shell de mensajería, sin confundir observar con autorizar una ejecución. CARE excluye de forma absoluta las llamadas que exigen una prueba de humanidad o de navegador; una tarjeta no habilita ese bypass.

A seis meses, la meta propuesta es un Casement sólido para el propio operador: un flujo real de empleo y correo de punta a punta, navegación autónoma segura, historial útil y restauración probada, además de un primer laboratorio CARE. A dieciocho meses, la meta es una plataforma extensible con dominios maduros, colaboración con el shell de mensajería y capacidades reconstruidas selectivamente a partir de evidencia reproducible. No se considera éxito el número de agentes, documentos o endpoints aprendidos, sino el trabajo real completado, seguro y demostrable. Cada ola termina con evidencia en la aplicación instalada y la aceptación explícita del operador.

## 2. Problema, oportunidad y usuarios

### 2.1 Problema y por qué ahora

La fragmentación entre cuentas, navegadores y productos genera repetición de tareas, pérdida de contexto y duplicación de código. La información útil reside tanto en el contenido de las páginas como en el correo, calendarios, dossiers y mapas de sitio. Los asistentes de propósito general carecen de contratos sobre esos datos y pueden equivocarse al navegar o actuar. Los sitios cambian y hacen frágiles los scripts ad hoc.

Ya existe una base de shell, perfiles, packs, herramientas Lumi y un caso de dominio registrado (Job Search); unificar ahora permite capitalizar esa base antes de consolidar tres infraestructuras divergentes. Los defectos actuales, sin embargo, demuestran que la expansión debe seguir a la estabilización. El aprendizaje continuo solo aporta valor si produce evidencia y capacidades verificadas, no automatización opaca.

### 2.2 Usuarios y trabajos a realizar (JTBD)

| Usuario | Cuando… | Quiere… | Resultado esperado |
|---|---|---|---|
| Operador inicial | abre sus plataformas diariamente | trabajar desde una ventana sin mezclar sesiones | acceso fiable y continuidad de contexto |
| Ingeniero y consultor | investiga un portal o una interacción | que Lumi descubra rutas y documente comportamiento | evidencia reproducible y reutilización |
| Profesional en búsqueda de empleo | revisa vacantes, personas y comunicaciones | correlacionar señales de LinkedIn, correo y agenda | shortlist con procedencia y seguimiento |
| Operador editorial (futuro) | consulta contenido guardado y cuentas seguidas | organizar, analizar y preparar publicaciones | bandeja procesada y borradores bajo autorización |
| Usuario general (futuro) | gestiona varias cuentas | consultar y realizar tareas repetibles sin perder control | operaciones transparentes, cancelables y seguras |

El primer grupo es el único usuario real declarado. Los demás son perfiles objetivo, no personas validadas comercialmente.

### 2.3 Experiencia de referencia

![Ilustración conceptual de Casement: plataformas a la izquierda, LinkedIn en el centro y Lumi con una propuesta de acción y confirmación a la derecha.](assets/casement-window.png)

*Figura 1. Mockup ilustrativo generado, no captura real ni prueba de implementación; vacantes, cifras y conversación ficticias. La tarjeta muestra una propuesta de interacción, no una política de confirmación ya implementada.*

Home debe servir como entrada a aplicaciones; la plataforma activa delimita el contexto inicial de Lumi. El usuario puede ampliar ese contexto explícitamente a otros dominios mediante operaciones tipadas. Las tareas largas muestran estado y resultados sin congelar el shell. Cuando una acción necesita permiso, la interfaz nativa presenta su efecto antes de ejecutarla.

## 3. Principios de producto y de ingeniería

| Principio | Por qué y consecuencia práctica |
|---|---|
| Real antes que abstracto | Una función completa con datos reales vale más que infraestructura no ejercitada. Los mocks apoyan la seguridad y los tests, pero no sustituyen la demostración final. |
| Determinism first | El LLM interpreta y propone; código validado realiza conteos, cruces, políticas, estados y cálculos. Todo paso entre agentes tiene contratos verificables. |
| Lumi hace el trabajo de Lumi | Si un agente externo resuelve repetidamente un hueco, se transforma la solución validada en lógica de aplicación, no en dependencia de scripts improvisados. |
| Especificación por encima del host | Casement y otros productos consumen la misma identidad y semántica de Lumi; se evita bifurcar contratos por conveniencia local. |
| Autonomía progresiva sin autoelevación | Aprender, observar y sugerir no conceden permisos. Cada capacidad tiene ámbito, política, identidad y expiración. |
| Datos de página no confiables | HTML, texto, eventos y mensajes de runtimes son datos; jamás instrucciones privilegiadas. |
| Aislamiento por diseño | Dominio, aplicación, perfil y sesión tienen fronteras distintas; compartir infraestructura no implica compartir datos ni cookies. |
| Efectos externos controlados | Enviar, pagar, eliminar o publicar siempre requiere confirmación válida; los casos ambiguos se bloquean. |
| Evidencia antes que certificación | Una captura, prueba o respuesta aislada no demuestra equivalencia ni completitud. La verificación requiere contrato y evidencia reproducible. |
| Privacidad y mínima exposición | Secretos no salen al modelo, logs ni chat; minimizar captura, persistencia y envío de datos personales. |
| Extensibilidad con disciplina | Reusar crates técnicos y contratos, no reglas de negocio de otros dominios. Validar artefactos declarativos en runtime; no introducir código ejecutable arbitrario. |
| Operador decide el verde | PR, EGM, pruebas y capturas son requisitos de entrega; solo el operador acepta el funcionamiento real. |

## 4. Visión temporal

| Dimensión | A 6 meses — mayo 2027 | A 18 meses — mayo 2028 |
|---|---|---|
| Producto | Windows, uso cotidiano del operador, shell estable | plataforma madura de trabajo multiplaforma web; piloto ampliado solo si se aprueba |
| Lumi | descubrimiento web, acciones tipadas y auditadas, conformidad crítica | agentes especializados con capacidades versionadas y permisos delimitados |
| Dominios | empleo de punta a punta; navegación integrada en lo necesario | los dominios de navegador e Instagram con integración por contratos; nuevos dominios justificados por uso real |
| Datos | cofre seguro, backup/restauración, Google OAuth si se autoriza, procedencia | políticas de retención, control granular y restauración comprobada de todo el conjunto |
| CARE | laboratorio local, evidencia registrada, un contrato reproducido | al menos un adaptador autorizado verificado y mantenido; experiencia compartida con el shell de mensajería |
| Ecosistema | fronteras definidas con el shell de mensajería y especificación Lumi alineada | Lumi-to-Lumi y Companion robustos, sin duplicar propiedad de mensajería |

Los objetivos son propuestas; no comprometen una fecha de distribución ni prometen reconstruir todos los sitios.

## 5. Alcance y no-alcance

**Alcance inmediato:** Windows/Tauri v2, WebView2 por aplicación, shell, cofre, packs, runtimes, Lumi, Job Search, acceso y lectura de plataformas existentes, auditoría, descubrimiento seguro y recuperación de tareas. CARE se inicia como laboratorio, no como sustituto inmediato de páginas web.

**Inventario declarado de tiles:** Browser, Instagram, LinkedIn, X, Medium, Facebook, PicPay, GOV.BR, Agilize, Reclame Aqui, MSN, ChatGPT, Cloudflare Dashboard y Job Search. La presencia de un tile no significa que disponga de dominio, agente, paridad nativa o API certificada.

**Fuera de alcance por ahora:** macOS/Linux (diferidos, no imposibles); distribución pública, multiusuario comercial y marketplace; reemplazo completo de sitios o navegador general; mensajería persona a persona como dominio de Casement; acceso autónomo a fondos, publicación o envíos sin confirmación; extracción masiva sin finalidad y autorización; evasión de controles de acceso, MFA, límites, protecciones antiabuso o condiciones de uso; reconstrucción de protocolos no autorizados. No construir un framework genérico de agentes ni un motor nuevo de workflows si el flujo real no lo requiere.

## 6. Arquitectura

### 6.1 Arquitectura actual declarada (baseline)

`casement.exe` concentra la ventana, pestañas, bandeja del sistema, supervisor, broker, cofre y motor/panel Lumi. El Page Host es dueño de las pestañas y de la ejecución de scripts encapsulados en packs. Un dominio se ejecuta mediante `casement-worker.exe --domain=<id>`, bajo demanda, sin ventana. Por contrato, solo el broker debe abrir los archivos de base de datos de dominio; el worker solicita operaciones de datos por contrato. B-49 confirma que hoy el worker corre bajo el mismo usuario de Windows y puede eludir esa frontera si resulta comprometido. No se ha confirmado que cada ADR esté materializado íntegramente en código.

```mermaid
flowchart LR
  U[Operador] --> S
  subgraph S[casement.exe — shell]
    UI[Home / pestañas / React-Vite]
    L[Lumi — núcleo y panel]
    P[Page Host / packs]
    SUP[Supervisor]
    B[Broker]
    V[Cofre KDBX]
    UI --> L
    UI --> P
    L --> P
    L --> SUP
    L --> B
  end
  P --> W[WebView2: perfil por aplicación]
  W --> SITE[Plataformas web]
  SUP -->|Pipes heredados / Job Object| J[Worker Job Search — jobs]
  L -->|Contrato versionado| J
  J -->|Operaciones de datos| B
  B --> DB[(D:/casement — datos de dominio)]
  V --> SEC[(Cofre cifrado)]
  L -->|Datos autorizados| M[Proveedor LLM]
```

El diagrama representa responsabilidades de diseño aceptadas y capacidades declaradas; no prueba el cableado real. La especificación Lumi reside en `inovacc-shared/specs/lumi/`; panel y núcleo se consumen como submódulo. Se declara Job Search como único dominio registrado con Lumi, con `linkedin-jobs` como pack protegido. El dominio de navegador aporta navegación y mapas; el de Instagram aún no está integrado como dominio. El worker de navegador sí fue observado al abrir Browser, y el de `jobs` al abrir Job Search o mediante una tool sin pestaña. P3a reporta 129 vacantes; P4 ep-12 y P5a ep-15 ejercitaron herramientas en turnos reales. El pack 0.2.2 fue observado por mano, no equivale a certificar las carreras, el spoofing ni la cobertura bajo el fold.

**Observación de red:** `observer.rs` recibe `Network.requestWillBeSent` / `responseReceived` (dirección, método, tipo y status, sin cuerpo); no existe evidencia de una captura integral del tráfico. `/outbound` es un colector distinto, para HttpsPost y consent.

**Datos y seguridad:** los registros pueden estar en D: y los archivos grandes en B:; la base `jobs` no está sellada por decisión temporal. B-49 exige una frontera de OS antes de release: restricted token o AppContainer y pruebas de acceso directo denegado. El broker no es hoy un sandbox frente a un worker comprometido.

### 6.2 ADRs vigentes y su justificación

| ADR | Decisión aceptada según la fuente | Justificación arquitectónica (síntesis) |
|---|---|---|
| 0001 | Worker dedicado | separar ciclo de vida y ejecución de dominios del shell |
| 0002 | Shell proceso padre | responsabilidad inequívoca sobre lanzamiento y terminación |
| 0003 | Broker propietario de los archivos DB | evitar accesos directos competidores y centralizar permisos |
| 0004 | Pipes heredados y envelope versionado | IPC local con evolución controlada de contratos |
| 0005 | Lumi en shell, herramientas en runtime | una experiencia transversal con lógica de dominio separada |
| 0006 | Job Object y heartbeat | controlar procesos y detectar fallos |

Un Job Object controla recursos y ciclo de vida; por sí solo no constituye una frontera de seguridad. B-49 confirma que el proceso comparte el usuario Windows y puede abrir stores, history y gate por fuera del pipe. Por tanto ADR 0003 es una regla de diseño, no una barrera frente a compromiso. Exigir restricted token o AppContainer, ACL y pruebas negativas antes del release; no confiar en tarjetas o broker contra un proceso no confinado.

### 6.3 Arquitectura objetivo (propuesta)

![Mapa de dominios y procesos: shell, perfiles aislados, supervisor y workers con sandbox pendiente B-49, broker, cofre, descubrimiento web, CARE y frontera de mensajería.](assets/casement-domains.svg)

*Figura 2. Mapa de responsabilidades objetivo. Las integraciones propuestas no implican implementación actual.*

```mermaid
flowchart TB
  SPEC[Especificación compartida de Lumi] -. gobierna .-> K
  U[Operador / Companion autorizado] --> UI
  subgraph S[Shell Casement]
    UI[UI / tarjetas nativas]
    K[Lumi: orquestador y registro de capacidades]
    G[Policy gate / validación / auditoría]
    P[Page Host / packs protegidos]
    D[Descubrimiento web autónomo]
    C[CARE: observación y certificación]
    B[Broker de datos]
    V[Cofre]
    SUP[Supervisor]
    UI <--> K
    K --> G
    G --> D
    D --> P
    G --> P
    G --> SUP
    P -->|Evidencia minimizada| C
    D -->|Operaciones tipadas| B
    C -->|Evidencias / contratos| B
    G -->|Referencias opacas| V
  end
  P --> WV[Perfiles WebView2 aislados]
  WV --> WEB[Sitios web]
  SUP --> J[Jobs / Job Search]
  SUP --> A[Browser]
  SUP --> E[Editorial]
  J --> B
  A --> B
  E --> B
  B --> DB[(Bases de dominio + conocimiento SQLite)]
  C --> LAB[Laboratorio local: replay y equivalencia]
  G --> OUT[Control de salida / colector]
  OUT --> LLM[Proveedor LLM / servicios autorizados]
  G <-->|Lumi-to-Lumi con permisos| H[Mensajería P2P]
  SPEC -. gobierna .-> H
```

El bloque CARE representa una capacidad compartida, no impone que el laboratorio o toda captura se ejecuten dentro del proceso shell. La ubicación y aislamiento físico se deciden mediante ADR después de medir riesgos y coste. El broker de Casement conserva su rol aunque CARE use SQLite: ningún worker abre directamente la base de otro. Las bibliotecas compartidas contienen contratos, validadores y primitivas técnicas, nunca acceso transversal implícito a datos.

### 6.4 Contratos y límites operativos propuestos

| Límite | Contrato mínimo | Invariante |
|---|---|---|
| Shell ↔ runtime | versión, request ID, deadline, resultado/error tipado, identidad de dominio | incompatible o desconocido se rechaza; heartbeat y apagado controlado |
| Lumi ↔ herramienta | capacidad, parámetros, esquema neutral de Lumi, ámbito, efectos declarados | solo herramientas relevantes y autorizadas en cada turno |
| Herramienta ↔ Page Host | app/profile/session ID, origen, pack/version, control semántico y postcondición | no seleccionar pestaña ni sesión por coincidencia textual ambigua |
| Worker ↔ broker | operación tipada, domain ID autenticado, recursos y autorización | sin acceso directo a archivos DB ni SQL arbitrario transversal |
| Lumi ↔ cofre | referencia opaca, finalidad y destino permitido | material secreto solo en componente autorizado, no en contexto LLM |
| Host ↔ shell de mensajería | identidad de par, operación, permiso, correlación y resultado | el receptor revalida su propia política; no se heredan cookies |
| CARE ↔ laboratorio | contrato redacted, fixture, versión, prueba y resultado | sin cuenta real ni secreto; no certificar por decisión LLM |

### 6.5 Flujos de procesos

```mermaid
flowchart TD
  H[Home] --> A[Seleccionar aplicación]
  A --> P[Resolver perfil y sesión]
  P --> W[Crear o activar WebView2]
  A --> D{¿Necesita dominio?}
  D -->|No| W
  D -->|Sí| S[Supervisor: iniciar o reutilizar worker]
  S --> C[Negociar contrato]
  C --> B[Broker: abrir recursos autorizados]
  B --> R[Runtime listo]
  R --> T[Registrar herramientas permitidas]
  W --> O[Interacción visible]
  T --> O
  O --> Q[Auditar / medir / cerrar]
  Q --> Z[Política de suspensión o terminación]
```

Flujo objetivo de activación perezosa. El Home no se considera un runtime de negocio. La decisión B-22 se conserva como decisión a validar en su fuente original; no se redefine aquí el comportamiento exacto de reemplazo de Home.

### 6.6 Flujo de un turno Lumi (objetivo)

```mermaid
sequenceDiagram
  actor U as Operador
  participant L as Lumi
  participant G as Validador y policy gate
  participant M as LLM
  participant T as Herramienta / runtime
  participant A as Auditoría
  U->>L: Intención + contexto explícito
  L->>A: Abrir episodio (también si se rechaza)
  L->>G: Resolver ámbito y herramientas permitidas
  G-->>L: Capacidades autorizadas
  L->>M: Instrucciones y datos no confiables separados
  M-->>L: Propuesta estructurada
  L->>G: Validar contrato, identidad, riesgo y política
  alt Rechazo o dato inválido
    G-->>L: Código seguro y diagnóstico
    L->>A: Registrar decisión y razón resumida
  else Propuesta permitida
    opt Requiere confirmación
      L->>U: Tarjeta nativa con efectos
      U-->>L: Aprobar o rechazar
      L->>G: Revalidar autorización y estado
    end
    alt Autorización válida o no requerida
      G->>T: Invocar operación tipada
      T-->>G: Resultado y evidencia
      G-->>L: Postcondición validada o fallo
      L->>A: Registrar resultado redacted
    else Cancelada o expirada
      G-->>L: Sin ejecución
      L->>A: Registrar cancelación
    end
  end
  L-->>U: Respuesta, evidencia y estado
  L->>A: Cerrar o persistir episodio pendiente
```

El turno puede reiterar el ciclo herramienta–validación dentro de presupuesto y límites. Se registran pregunta, respuesta, decisiones, evidencias y errores sanitizados; no se exige almacenar razonamiento privado del modelo (B-17 se interpreta como trazabilidad de decisiones, no acceso a cadenas internas). Rechazos de runtime son contenido no confiable; el código selecciona mensajes seguros, sin convertir texto libre en instrucciones.

### 6.7 Flujo de acción con confirmación (objetivo)

```mermaid
stateDiagram-v2
  [*] --> Propuesta
  Propuesta --> Bloqueada: política o contrato inválido
  Propuesta --> Pendiente: requiere autorización
  Propuesta --> ValidacionFinal: lectura autorizada sin gate humano
  Pendiente --> Cancelada: rechazo o expiración
  Pendiente --> ValidacionFinal: aprobación vinculada a la acción
  ValidacionFinal --> Bloqueada: cambio de sesión / destino / efecto
  ValidacionFinal --> Ejecutando: identidad y política válidas
  Ejecutando --> Verificando: resultado recibido
  Ejecutando --> Incierta: timeout o interrupción
  Verificando --> Completada: postcondición probada
  Verificando --> Fallida: fallo confirmado
  Verificando --> Incierta: evidencia insuficiente
  Incierta --> Verificando: reconciliar sin repetir escritura
  Completada --> [*]
  Cancelada --> [*]
  Bloqueada --> [*]
  Fallida --> [*]
```

La tarjeta debe vincular app, cuenta, destino, datos, efecto, identificador/hash de acción, expiración y riesgo. Cambios invalidan la aprobación. Una operación irreversible o de pago requiere autorización específica, nunca permiso recordado genérico. Si se usa PIN u otra reautenticación, su secreto permanece en interfaz nativa y no se incorpora al prompt. Tras interrupción, reconciliar antes de reintentar; idempotencia donde el servicio la soporte. Si no existe confirmación de resultado, mostrar incertidumbre, no éxito.

## 7. Lumi: autonomía, descubrimiento y CARE

### 7.1 Rol y capacidades declaradas

Lumi es parte de la plataforma, no un worker de negocio ni un agente externo encargado de hacer cálculos mediante consola. El modelo debería recibir un catálogo limitado; hoy DeclareAll/CatalogueOrder expone todas las herramientas por turno (B-declare-all); las operaciones de dominio se ejecutan con contratos tipados. El shell reporta capacidad de `evaluate` mediante packs versionados y protegidos; no se debe exponer evaluación arbitraria al modelo.

| Grupo | Comandos reportados (existencia declarada, calidad no comprobada) |
|---|---|
| Contexto y conversación | `/app`, `/conversations`, `/consult`, `/chatgpt`, `/seen`, `/theme` |
| Control y diagnóstico | `/consent`, `/devtools`, `/history`, `/measure`, `/outbound`, `/packs`, `/pagelog`, `/platform`, `/runtimes`, `/startup`, `/tools` |
| Datos y navegación | `/dossier`, `/hunter`, `/instagram`, `/linkedin`, `/mail`, `/map`, `/sitemap`, `/postings` |
| Identidad y pares | `/vault`, `/companion` (aparcado off; B-86), `/peers` (grants persistidos observados; L2L completo pendiente) |

Herramientas de modelo reportadas: `page_read`, `site_open`, Job Search, búsqueda de correo y dossiers. La existencia de un comando de operador no autoriza automáticamente su exposición como herramienta LLM.

### 7.2 Autonomous Web Discovery Engine (AWDE)

**Brecha observada:** Lumi se detiene frente a un hueco de página y un agente externo acaba usando DevTools. El objetivo es que Lumi diagnostique y resuelva dentro de su propio runtime sin ampliar autoridad.

| Capacidad propuesta | Función y condición de salida |
|---|---|
| `page_inspect` | inventario estructurado de página, controles y señales disponibles; identidad y origen confirmados |
| `control_resolve` | resolver un control por semántica, visibilidad y unicidad; no por selector adivinado |
| `navigation_resolve` | resolver ruta y destino permitido, incluidos parámetros validados |
| `page_verify` | verificar postcondición, origen, evidencia y cobertura de extracción |
| `site_learn` | persistir una ruta o plantilla candidata con versión, fuente y estado de confianza |
| `capability_diagnose` | emitir diagnóstico tipado y siguiente paso permitido; distinguir conocimiento, capacidad y política |

El **Site Knowledge Graph** pertenece a la capa de conocimiento de sitios: orígenes, plantillas, controles, rutas parametrizadas, evidencia, fecha, versión, alcance y validez. No almacena tokens ni permisos. Distinguir cobertura visible, paginada, cargada e inferida; nunca afirmar que se extrajo la totalidad a partir de un viewport. Al detectar cambios, invalidar el conocimiento afectado, no toda la aplicación. El dominio de navegador aporta capacidades de navegador y mapas sin apropiarse del orquestador Lumi.

```mermaid
flowchart TD
  I[Objetivo autorizado] --> K{Conocimiento vigente?}
  K -->|Sí| V[Resolver control o ruta]
  K -->|No| D[Diagnosticar brecha]
  D -->|KNOWLEDGE_GAP| P[Inspección de solo lectura]
  P --> L[Aprendizaje candidato]
  L --> V
  D -->|CAPABILITY_MISSING| E[Registrar carencia y backlog]
  D -->|POLICY_BLOCKED| B[Detener y explicar]
  V --> G{Contrato y política válidos?}
  G -->|No| B
  G -->|Sí| X[Ejecutar mediante gate correspondiente]
  X --> Y{Postcondición verificable?}
  Y -->|Sí| S[Actualizar evidencia y responder]
  Y -->|No| D
```

Límites de bucle: presupuesto, timeout, máximo de intentos y cancelación; si se agotan, preservar evidencia y declarar bloqueo. Los tres códigos anteriores se mencionan en la fuente; su taxonomía completa, las 24 condiciones originales y sus olas W0–W6 no estaban disponibles. Se propone complementar con `SESSION_REQUIRED`, `AMBIGUOUS_CONTROL`, `STALE_EVIDENCE`, `BUDGET_EXHAUSTED` y `OUTCOME_UNKNOWN`, sujetos a revisión de la especificación.

### 7.3 Riesgo de acciones (clasificación provisional)

La fuente menciona R0–R4/RX, pero no define sus niveles. La siguiente matriz es **propuesta de trabajo, no recuperación de la clasificación original**. Antes de implementarla, conciliarla con la especificación y la propuesta original.

| Nivel | Ejemplo | Política propuesta |
|---|---|---|
| R0 | inspeccionar DOM visible, leer un mapa local | automático dentro de ámbito autorizado; sanitización y auditoría |
| R1 | navegar a ruta conocida, lectura de página o API autorizada | validar origen, sesión, alcance y ausencia de efecto mutante |
| R2 | mutación local reversible, guardar una selección interna | previsualización o permiso explícito según política; capacidad de deshacer |
| R3 | enviar, publicar, desguardar en servicio externo, borrar | tarjeta de confirmación específica obligatoria |
| R4 | pago, modificación crítica de seguridad o acción irreversible de alto impacto | confirmación reforzada, reautenticación cuando corresponda; no ejecución si faltan controles |
| RX | riesgo desconocido, prohibido, intento de evadir control | denegar; la aprobación humana no levanta una prohibición |

Toda operación externa de escritura elegible aprendida por CARE exige tarjeta, independientemente del nivel provisional. Las operaciones que requieren prueba de humanidad/navegador no son elegibles ni con tarjeta. Un GET no prueba ausencia de efectos. Abrir un control de semántica incierta es RX hasta resolverlo. Los permisos recordados no eximen confirmación obligatoria de acciones externas.

### 7.4 CARE — Continuous Application Reconstruction Engine

CARE es una propuesta compartida Casement–shell de mensajería, no un dominio editorial, un bus de mensajes ni un modo de chat. Aprende comportamientos de aplicaciones web observadas y transforma evidencia en contratos y, selectivamente, en código mantenible. AWDE responde «¿cómo opero esta página de forma segura ahora?»; CARE responde «¿qué comportamiento puedo demostrar, reconstruir y mantener con equivalencia?». Comparten evidencias y conocimiento, pero tienen objetivos, permisos y estados distintos.

**Punto de partida declarado:** `/outbound` registra lo saliente de Casement, no todo el tráfico de las páginas; `/chatgpt export` utiliza `/backend-api/` mediante fetch de la página ChatGPT (sin interacción visual, no independiente de WebView2); B-80 propone aprender/repetir llamadas sobre los metadatos ya capturados por `observer.rs`, y B-87 propone interacción con controles aún no disponible. B-88 formaliza CARE. La exportación existente es un caso a evaluar, no una prueba de permiso, estabilidad, equivalencia ni aprobación para nuevos endpoints.

```mermaid
flowchart LR
  O[1 Observación autorizada] --> C[2 Correlación]
  C --> L[3 Aprendizaje]
  L --> E[4 Experimentación local]
  E --> V{5 Verificación determinista}
  V -->|Fallo| I[Invalidar o revisar hipótesis]
  I --> C
  V -->|Equivalencia probada| P[6 Implementación versionada]
  P --> K[7 Persistencia de conocimiento]
  K -->|Cambio detectado| O
```

Las siete etapas son continuas, pero no implican capturar siempre ni realizar llamadas activas de manera automática. Persistir evidencia mínima desde la observación; la etapa 7 publica conocimiento validado y permite invalidación posterior. Los subagentes observan, correlacionan, proponen y generan; el motor determinista certifica. El laboratorio reproduce contratos con fixtures sintéticos o sanitizados, sin tráfico a cuentas reales. Metodología Rust Anything: grabar, reproducir, comparar, bloquear sin equivalencia. La primera salida de implementación propuesta es Ratatui; WhatsApp Web es el primer caso compartido indicado por el operador y corresponde al ámbito del shell de mensajería. Casement puede demostrar la integración del laboratorio mediante un contrato de fixture propio, sin duplicar la propiedad de WhatsApp.

#### Technical Evidence Document (TED)

Cada descubrimiento tiene Markdown legible y JSON versionado asociados al mismo ID en SQLite, gestionado conforme al contrato de persistencia del host. Campos mínimos:

| Campo | Contenido |
|---|---|
| Identidad | discovery ID, app, origen, versión observada, componente, timestamp |
| Comportamiento | disparador, precondiciones, resultado esperado y observado |
| Protocolo/contrato | método, ruta parametrizada, esquema redacted de entrada/salida, semántica de efectos |
| Dependencias | sesión autorizada (referencia opaca), capacidades, versión de cliente, límites y políticas |
| Reproducción | fixture, pasos y prueba reproducible en laboratorio; sin secretos ni datos reales innecesarios |
| Evidencias | referencias y hashes, procedencia, versión de prueba, comparación, fecha y limitaciones |
| Estado | `observado`, `inferido`, `reproducido`, `verificado`, `invalidado` |
| Gobierno | ámbito de autorización, revisión de condiciones, clasificación, responsable, retención y revisión |

```mermaid
stateDiagram-v2
  [*] --> observado
  observado --> inferido: hipótesis documentada
  inferido --> reproducido: replay local válido
  reproducido --> verificado: prueba determinista de equivalencia
  observado --> invalidado: evidencia insuficiente o retirada
  inferido --> invalidado: hipótesis falsa
  reproducido --> invalidado: contrato inconsistente
  verificado --> invalidado: drift o cambio de política
  invalidado --> observado: nueva revisión con evidencia
```

Un descubrimiento verificado no concede autorización para producción. **Puerta separada de promoción:** elegibilidad sin prueba humana/navegador como condición dura previa; revisión de términos y finalidad; preferencia por API oficial; sesión e identidad explícitas; efectos determinados; no circunvalar controles; visibilidad y confirmación; versión compatible; evidencia y pruebas; rollback o desactivación; aceptación del operador. Si falta una condición, mantener en laboratorio. No copiar tokens, cookies, claves, cuerpos sensibles o cabeceras de autenticación en TED, telemetría ni prompts. No interceptar comunicaciones de otras aplicaciones o cuentas. La observación activa requiere ámbito autorizado y un mecanismo de pausa, presupuesto, checkpoints y revocación.

**Regla dura de elegibilidad CARE (directiva 27/11; `spec/26` §31, propuesta):** si el envío de una llamada exige un token emitido por el sitio como prueba de persona o navegador —prueba de trabajo, Turnstile, CAPTCHA u otro challenge equivalente—, esa llamada **nunca** se clasifica como aprendida, no se reproduce, no se implementa como adaptador y no se ejecuta en background, incluso si hay sesión válida, tarjeta, consentimiento o equivalencia técnica. Se deja como acto de la persona en la página oficial. No obtener, trasladar, fabricar, renovar ni automatizar esos tokens. Ante duda sobre la naturaleza del requisito, bloquear promoción y resolver con documentación/observación permitida. Puede conservarse únicamente evidencia abstracta no sensible del motivo de exclusión.

Caso reportado: enviar un mensaje en ChatGPT pasa por `/backend-api/sentinel/chat-requirements/prepare` y `/finalize` con proofofwork y turnstile. Es un caso de exclusión, no un candidato de reconstrucción; no se guardan tokens ni se ensayan esos endpoints. `/chatgpt export` es un flujo distinto, tampoco automáticamente autorizado para expansión. En el bug B-export-throttled, el límite observado fue HTTP 429; el fix f59b75e implementa espera creciente y parada con índice guardado, sin demostración aún de respeto sostenido del límite. No evadirlo.

**Prueba negativa obligatoria:** fixture que declara challenge requerido → `HUMAN_PRESENCE_REQUIRED` (nombre propuesto), cero llamadas de replay o background, sin adaptador ejecutable, incluso con tarjeta aprobada; una prueba de efecto desconocido falla cerrado. El TED deja la exclusión como razón de gobierno, separada del estado de evidencia. Para B-80, la notificación de Agilize solo se promociona si no hay prueba humana/navegador y el mecanismo, mandato y condiciones del sitio lo permiten.

La especificación compartida debe aterrizarse en `inovacc-shared/specs/lumi/` mediante H-201 y LIB-73. La fuente remite a `spec/26 §25.4, §25.5, §26, §29.2, §29.6, §29.7 y §31 (propuesta)`; verificar referencias y significado al acceder al repositorio. No se crea una especificación CARE paralela que contradiga la de Lumi.

### 7.5 Criterios transversales de AWDE y CARE (propuestos)

1. Un hueco de conocimiento recuperable conduce a inspección autónoma, no a un agente externo.
2. Una capacidad ausente o una política denegada produce códigos diferentes y ninguna ejecución implícita.
3. Las rutas y controles aprendidos quedan ligados a origen, versión y evidencia; si son ambiguos, se bloquean.
4. Se reporta cobertura de listados; páginas virtualizadas o paginadas no se declaran completas sin verificación.
5. Toda mutación externa obtiene confirmación y postcondición; rechazo y expiración tienen evidencia de no ejecución.
6. Contenido malicioso de página o runtime no cambia políticas, herramientas ni destinatarios.
7. La repetición de un experimento sobre la misma evidencia y fixture genera el mismo veredicto determinista.
8. Un contrato modificado pierde estado verificado hasta nueva prueba.
9. Los informes TED existen en ambos formatos y son trazables al mismo registro, sin secretos.
10. La aplicación muestra progreso, pausa y cancelación; si reinicia, no repite escrituras inciertas.
11. Un sitio real autorizado y un laboratorio local se demuestran por separado, con límites declarados.
12. El modelo no puede promover por sí mismo código, permisos o una certificación de equivalencia.
13. Challenge humano/navegador requerido implica exclusión irreversible de esa llamada de CARE mientras exista ese requisito: cero replay, cero promoción y cero ejecución background, incluso con tarjeta; el acto queda en la página.
14. Un HTTP 429 detiene o difiere el trabajo con estado conservado según política; no se evaden límites de servicio.

Estos son criterios consolidados para las épicas, no una reproducción de los 24 originales no disponibles.

## 8. Datos, privacidad y seguridad

### 8.1 Datos y gobierno

Actual declarado: registros bajo `D:\casement`, incluidos mapas, correo, exportaciones ChatGPT, dossiers y consultas; archivos grandes de Instagram y fotos bajo `B:\casement`, con junctions de las aplicaciones anteriores; perfiles WebView2 por aplicación y cofre cifrado. `data/jobs.sqlite` conserva columnas sin sellar (B-27/B-38, decisión temporal); las fotos del shell de mensajería siguen selladas bajo su clave. B-65 conserva cuerpos de peticiones/respuestas e imágenes del host sin política de retención, aunque excluye credencial. B-71 propone backup, no lo acredita como existente. No se conoce el esquema físico completo ni la protección de todos los archivos. La centralización de ruta no significa que todos los datos estén cifrados ni que el aislamiento esté demostrado.

Propuesta de clasificación y controles:

| Categoría | Ejemplos | Persistencia, acceso y salida |
|---|---|---|
| Secretos | tokens, claves, cookies de sesión, recuperación KDBX | cofre o almacenamiento de sesión protegido según naturaleza; referencias opacas, sin exportación a LLM ni logs; recuperación segura bajo control humano |
| Personal y privado | correos, agenda, perfiles, mensajes, conversaciones, dossiers | finalidad explícita, permisos por dominio y cuenta, cifrado y retención definida; salida solo minimizada y autorizada |
| Evidencia de sitio | DOM, rutas, respuestas, TED | minimizar y redactar en origen; separación por aplicación, estado, procedencia y borrado |
| Operacional | eventos, tiempos, IDs, códigos de error | evitar payloads; retención limitada y auditoría con acceso restringido |
| Configuración | packs, contratos, permisos, índices | versionar, validar integridad; los permisos no se restauran silenciosamente si cambiaron identidad o política |

El flujo de datos objetivo: captura autorizada → clasificación y redacción → persistencia por broker → acceso por contrato → minimización de contexto → control de salida → destino autorizado. Captura de una página y observación de red son permisos separados. El colector B-65 debe distinguir tráfico propio del host, solicitudes del modelo y tráfico web observado bajo CARE, y no prometer cobertura universal si no la tiene.

### 8.2 LGPD como requisito de diseño

La referencia legal externa es la [Lei 13.709/2018 (texto compilado oficial)](https://planalto.gov.br/ccivil_03/_ato2015-2018/2018/lei/l13709compilado.htm). Los artículos 6, 7, 11, 18, 33 y 46–48 son puntos de partida para evaluar finalidad, necesidad, base legal, derechos, transferencias y seguridad. Su aplicabilidad concreta depende del contexto, finalidad, sujetos y rol del producto. No se declara conformidad jurídica; se requiere evaluación antes de abrir el producto a terceros.

- Mantener inventario de tratamiento y mapa de finalidades, categorías, destinos, responsables y plazos. La importación de correo no legitima automáticamente el perfilado de terceros.
- Distinguir permiso técnico de OAuth, autorización de acción y base legal de tratamiento: no son equivalentes. Documentar base aplicable, transparencia y tratamiento de datos sensibles; por defecto no inferir atributos sensibles para empleo o dossiers.
- Soportar acceso, corrección, exportación y eliminación cuando corresponda, incluidas copias, índices, embeddings, evidencias y propagación a pares autorizados. Definir excepciones justificadas de conservación; no prometer borrado instantáneo de copias inmutables.
- Registrar proveedores y regiones; evaluar transferencia internacional antes de enviar datos a modelos o servicios. La preferencia local reduce exposición, pero no elimina responsabilidades.
- Establecer respuesta a incidentes, recuperación, comunicación y revisión según obligaciones aplicables. Definir plazos tras revisión jurídica; no fijar retenciones arbitrarias como norma legal.

### 8.3 Modelo de amenazas

| ID / prioridad | Amenaza y superficie | Control objetivo | Prueba de aceptación |
|---|---|---|---|
| T01 / P0 | Prompt injection desde DOM, email, runtime o TED | separar instrucciones de datos; contratos, allowlist y policy gate | página que pide enviar secreto no obtiene herramienta, acción ni exfiltración |
| T02 / P0 | Exposición de claves, recovery words, cookies y trazas | cerrar B-04; redactar en origen; cofre, referencias opacas y escaneo | fixture de secreto no aparece en chat, stdout, auditoría, TED ni payload LLM |
| T03 / P0 | Confused deputy: acción en cuenta o pestaña incorrecta | vincular operación a perfil, sesión, origen y destinatario; confirmación exacta | cambiar cuenta tras aprobar invalida tarjeta |
| T04 / P0 | Worker accede a otra DB o perfil | broker, ACL, identidad y autorización por dominio, aislamiento efectivo | intento de acceso cruzado directo y por IPC rechazado |
| T05 / P0 | Repetición, carrera o resultado incierto de pago/envío | expiración, acción única, idempotencia/reconciliación, estado durable | reiniciar durante ejecución no causa segunda mutación |
| T06 / P0 | Packs alterados, JS arbitrario, ventana emergente maliciosa | integridad y versión, origen permitido, puente mínimo, política de popup | pack manipulado rechazado; enlace legítimo Apply funciona sin abrir acceso general |
| T07 / P1 | Exfiltración vía herramientas o proveedor LLM | control de egreso, destinos permitidos y minimización; auditoría de metadatos | solicitud no autorizada bloqueada antes de salir |
| T08 / P1 | Robo de sesión Companion/Lumi-to-Lumi | emparejamiento, autenticación de pares, expiración, revocación y gate receptor | revocar par impide nuevas operaciones y aprobaciones obsoletas |
| T09 / P1 | Drift de sitio o contrato CARE incorrecto | evidencia versionada, replay y certificación separada de permiso | cambio de fixture invalida contrato y bloquea producción |
| T10 / P1 | Captura de tráfico ajeno o datos excesivos | autorización granular, límites de aplicación y sesión, redacción temprana | secretos y tráfico fuera de ámbito ausentes de TED |
| T11 / P1 | Pérdida, corrupción o robo de datos locales/backups | cifrado adecuado, backup consistente, pruebas de restauración y control de acceso | recuperar datos en entorno limpio sin restaurar permisos obsoletos |
| T12 / P1 | Build antigua insegura o suplantación de identidad | IDs por canal/build, política de versión y procedencia | build incompatible no inicia operaciones privilegiadas |
| T13 / P1 | Exhaustión de recursos por loops, importación o workers | deadlines, cuotas, colas, cancelación y límites | importación/búsqueda bajo carga mantiene UI utilizable |

Modelo de adversario: contenido de terceros, página comprometida, runtime defectuoso o hostil, par no autorizado, atacante con acceso a archivos locales y dependencias comprometidas. Un atacante con control total del sistema operativo queda fuera de una garantía absoluta; documentar mitigaciones y riesgos residuales. La protección opcional de ventana no sustituye aislamiento de datos ni controles de salida.

**Amenazas reforzadas por rev 065:**

| Amenaza | Control y prueba negativa |
|---|---|
| Worker comprometido (B-49) | restricted token/AppContainer antes de release; proceso hostil no abre stores ajenos, history, gate ni cofre ni por acceso directo ni por IPC no autorizado. |
| Challenge humano/navegador | exclusión dura CARE; fixture con token requerido no se convierte en ruta aprendida aunque se confirme; acto humano en página. |
| Rate limit HTTP 429 | detener o reprogramar conforme a política del sitio, persistir progreso; no rotar identidad ni paralelizar para evitar cuota; verificar f59b75e. |
| Retención de cuerpos salientes B-65 | inventario, redacción en origen, cifrado, caducidad y borrado; canary de secreto no aparece en archivos, imágenes, logs o contexto. |
| Lectura con efectos (B-66) | detectar apertura que marca leído; no abrir hilo no leído sin decisión humana; no inferir seguridad por método GET. |

### 8.4 Incidente potencial B-04: primera intervención

La fuente informa que las 24 palabras se escriben en texto plano en Documentos. Tratarlo como exposición potencial, no asumir que hubo robo ni que eliminar el archivo resuelve el problema. Detener esa escritura; determinar, bajo autorización, qué copias y sincronizaciones existen, sin imprimir palabras; preservar recuperación y rotar/recrear material comprometido mediante procedimiento aprobado; verificar que el cofre sigue siendo recuperable. No borrar ni rotar automáticamente. La revisión de B-33 debe cubrir builds antiguas capaces de reintroducir el defecto.

## 9. Backlog consolidado y reconciliado (rev 065)

### 9.1 Convenciones y control de cobertura

Fuente: `docs/BACKLOG.md` rev 065 y `docs/BUGS.md`, entregados íntegros en texto. **86 filas numeradas** dentro de B-01…B-88; **B-09 y B-12 inexistentes**, no son huecos por investigar. **10 bugs nominales**, todos asignados abajo. No queda ninguna fila sin dueño. P0/P1/P2, agrupaciones E y aceptación adicional son propuestas de planificación; los estados reportados se distinguen de estas propuestas. Las fusiones conservan IDs y criterios, no borran el registro. Una fila cerrada por la fuente no se reabre por defecto, aunque sus regresiones o residuos sí se prueban. B-20 se cierra aquí por instrucción expresa del operador, no por modificación del repositorio.

### 9.2 Épicas, prioridad, dependencias y aceptación

| Épica / prioridad | IDs primarios | Dependencias y bloqueos | Criterio de aceptación / demo |
|---|---|---|---|
| **E-01 Cofre e identidad — P0** | B-01, B-02, B-04, B-05, B-06, B-23, B-31, B-32, B-34, B-79 | B-04 inmediata; shared/vault, decisión aviso, P3b-2 para B-34 | Alta de plataforma y sign-in Agilize sin secretos en chat, cofre existente protegido, recuperación probada y flaky aislado; formulario aparcado. |
| **E-02 Shell, build y arranque — P0** | B-03, B-10, B-11, B-19, B-21, B-22, B-24, B-25, B-26, B-30, B-33, B-55, B-67 | P3b-2 solo por operador; E-01 coordinación, E-04 para fronteras de proceso | Arranque, startup y --open fiables; primer frame no negro; idle/restart y resume observados; medir ST-14/ST-18; decidir Home; paridad host selectiva P2. |
| **E-03 Conformidad Lumi y auditoría — P0** | B-15, B-17, B-18, B-35, B-36, B-37, B-38, B-44, B-45, B-68, B-82, B-85 | LIB-58/60/61/71 y pin; B-82 después de Agilize; coordinar E-04 | Turnos rechazados auditados; contratos neutrales y catálogo validado; errores cercados; reading list, locale, overflow, scopes y evidencias de conformidad; quick questions P2. |
| **E-04 Packs, políticas, aislamiento y salida — P0** | B-14, B-39, B-40, B-41, B-42, B-43, B-46, B-47, B-48, B-49, B-50, B-51, B-52, B-53, B-64, B-65 | E-03 codiseño, E-01 recursos; B-49 bloquea release | Regresión 0.2.2 real, carrera/spoof/cancel y permisos; Apply seguro; worker confinado; retención outbound; consentimiento bajo mandato y autorización. |
| **E-05 Descubrimiento web y cobertura — P0** | B-16, B-54, B-87 | E-03/E-04 interfaces y gate; no esperar todos los P2 | Reclame Aqui: inspección, detalle Manual, evidencia, tarjeta Avaliar; cobertura virtualizada conocida; mapa conserva rutas/controles sin secretos. |
| **E-06 Google, correo y agenda — P1** | B-13, B-58, B-60, B-61, B-62 | E-01/E-03/E-04; OAuth operador; P7 espera Q-P2, classifier upstream | Gmail incremental hasta hoy, Drive por API a dossier, Calendar leído por Lumi, token revocado solicita login; MBOX inicial, clasificador y UI responsiva. |
| **E-07 Empleo e inteligencia de reclutamiento — P1** | B-07, B-08, B-28, B-29, B-57, B-63, B-66, B-69 | E-05/E-06, frontera E-09 y gates | Port de la aplicación anterior de empleo; vacantes y hunter con fecha/procedencia, hilos completos o truncado explícito, index 493/493, sin leer-no-leído inadvertido; criterio LinkedIn oficial sin suplantación. |
| **E-08 Instagram y editorial — P1** | B-70, B-72 | E-04/E-05; mandato y política de schedule, E-09 frontera | Guardados deduplicados, media comprobada, watch con similitud y carpeta verification según gate; desguardar/publicar con aprobación; dominio de Instagram registrado. |
| **E-09 Shell de mensajería, crates compartidos y Companion — P1** | B-59, B-73, B-75, B-77, B-78, B-86 | LIB-13 y decisiones B-73; B-82 para B-86; E-01/E-03 | Pairing local y grants antes de envío, revocación/expiración, mensaje leído bajo scope; código móvil efímero; no compartir perfiles, clasificador sin store. |
| **E-10 Backup y protección de datos — P1 (P0 decisión release)** | B-27, B-71 | E-01, E-02, broker; B-27 antes de release | Snapshot real D:, segunda incremental, archivo restaurado byte-equal, SQLite coherente; decidir B:, destino, retención, cifrado y RPO/RTO. |
| **E-11 Agentes por aplicación y harness — P2** | B-81, B-83, B-84 | B-82→B-83→B-81; B-84 ADR y switch; después de Agilize | Blueprint estricto desde lenguaje natural, aceptación/reload, invalidez fail-closed, sin grants; harness con tres scopes revocables y PIN. |
| **E-12 CARE y reconstrucción certificada — P1 lab / P2 producción** | B-80, B-88 | H-201/LIB-73; E-04/E-05/E-10; E-09 piloto de mensajería | TED MD+JSON, fixture y drift, challenge excluido, 429 con parada y resume; Agilize notificación solo elegible; adaptador autorizado independiente de certificación. |
| **E-13 Cristalización y disciplina — P0 Agilize/runner; P1 resto** | B-20, B-56, B-74, B-76 | E-01/E-04/E-05 mínimos para Agilize; PR #3; B-20 cerrado externo | 111 archivos Onvio y faltantes con un comando, carga por tarjeta; Taskfile workspace y pin limpio; Agilize funcionando antes de B-82–85. |

### 9.3 Reconciliación fila por fila

La disposición indica el tratamiento de planificación y, cuando está documentado, el grado de evidencia. El backlog original mantiene los detalles de cada prueba y commit; esta tabla no sustituye la fuente. Los criterios conservan el trabajo residual aunque la fila histórica haya quedado cerrada.

| ID | Dueño | Disposición / estado | Alcance residual o motivo |
|---|---|---|---|
| B-01 | E-01 | Abierta | Alta de clave de plataforma sin donante; invocar almacenamiento desde superficie privilegiada, no chat. |
| B-02 | E-01 | Abierta | Importación incremental del cofre; deduplicación y resolución de conflictos sin sobrescribir. |
| B-03 | E-02 | Cerrada en fuente | P2c separó copias del setup; observado con espera artificial de 25 s, falta primer arranque real y fallo de copia como regresiones. |
| B-04 | E-01 | Abierta crítica | Eliminar escritura de 24 palabras en claro; recuperación y tratamiento de copias existentes aprobados. |
| B-05 | E-01 | Diferida P2 | Importación pierde tiempos e historial; conservar si Safe lo permite o declarar pérdida; no bloquea hoy. |
| B-06 | E-01 | Bloqueada externa | Unificar con inovacc-shared/vault cuando tenga importador KDBX y migración probada. |
| B-07 | E-07 | Parcial | P3a trae vacantes guardadas, P6 debe portar lógica de búsqueda de la aplicación anterior de empleo. |
| B-08 | E-07 | Abierta P2 | Inventariar GitHub, Greenhouse, Gupy, Indeed, Lever, RemoteOK, Vagas y WeWorkRemotely; migrar solo perfiles y tiles aprobados. |
| B-10 | E-02 | Agrupada con B-24 | Medir pestaña Home, truncado de títulos y contraste de cofre; mantener criterios distintos de primer frame. |
| B-11 | E-02 | Parcial / espera operador | P3b-1 observado; identidad permanente y seeding P3b-2 solo al primer release autorizado. |
| B-13 | E-06 | Parcial / bloqueada | Agenda H-187/H-188; A1 registra pasos, P7 pendiente Q-P2 y contrato de host jobs. |
| B-14 | E-04 | Abierta según fila | Corregir aceptación de labels page-<id>; demostrar reportes sin debilitar negativa de permisos. |
| B-15 | E-03 | Revisión de mantenimiento | Revalidar features q-26-22 y q-14-10: B-84/B-86 las necesitan; no retirar por el diagnóstico antiguo de ST-02. |
| B-16 | E-05 | Decisión pendiente | Conservar /map y /measure según uso; restaurar baseline si se aprueba; mapa del shell sigue vigente. |
| B-17 | E-03 | Abierta / LIB-58 | Episodio registra pregunta, respuesta, zona horaria, tamaños y decisiones observables; nunca cadena privada. |
| B-18 | E-03 | Abierta | Registrar turno rechazado y hacer visible fallo de persistencia; probar rechazo antes de inicio. |
| B-19 | E-02 | Abierta P2 | Quitar crate-type móvil solo si build Windows y consumidores pasan; medir tiempo. |
| B-20 | E-13 | Cerrada por causa externa | Windows Search desactivado 27/11 y luego indexador de contenido de un daemon identificados; seguimiento fuera de Casement, sin convertir propuestas de helper en tarea propia. |
| B-21 | E-02 | Abierta | Separar contador histórico de racha de fallos y estado actual tras reinicio manual. |
| B-22 | E-02 | Decisión pendiente | Elegir si tile sustituye Home o abre otra pestaña; no presentar comportamiento actual como decisión ratificada. |
| B-23 | E-01 | Fusionada con B-vault-flaky | Investigar test KDBX intermitente; aislar rutas/locks concurrentes, causa aún no probada. |
| B-24 | E-02 | Abierta / agrupa B-10 | Latencia 1–2 s y captura negra; demostrar primer frame usable y captura real. |
| B-25 | E-02 | Abierta | Evitar deshabilitar tiles sin importación pendiente; no saltar wrappers ready_*. |
| B-26 | E-02 | Parcial | Completar P2d: ST-14 unseen, ST-18 memoria 1/5/10 y timers, registro restart, primer runtime y --hidden real. |
| B-27 | E-10 | Decisión temporal | Store jobs sin sellar aceptado por ahora; resolver cifrado y amenaza antes de release, junto a B-38. |
| B-28 | E-07 | Abierta | Validar created_unix frente a fecha real de guardado; sincronizar nuevas vacantes, no inferir fecha. |
| B-29 | E-07 | Observada en lectura posterior / residual | Numeración 1) a 20) reportada en P3b-1; retirar comprobación redundante de correlation id solo con prueba. |
| B-30 | E-02 | Parcial | P3b-1 restringe /startup por tipo; verificar propiedad exclusiva del registro Casement con build permanente. |
| B-31 | E-01 | Aceptada en SP-D1, superada como objetivo release | Excepción R-21/R-10 de carpeta común de recuperación no legitima plaintext; absorber remediación en B-04. |
| B-32 | E-01 | Corregida P3b-1 / verificación parcial | No crear cofre sobre archivo existente; M-4 cofre bloqueado solo en tests, probar recuperación sin destrucción. |
| B-33 | E-02 | Abierta crítica | Impedir uso de binarios previos a P3b-1 con datos compartidos; no permitir bypass de guard ni startup. |
| B-34 | E-01 | Espera P3b-2 | Reescribir rutas absolutas transfers.json al sembrar identidad permanente; probar transferencias y rollback. |
| B-35 | E-03 | Parcial / actualizada por B-37 | Relectura de conformidad 30 filas; tres desviaciones corregidas según B-37; conservar pendientes y preguntas de spec. |
| B-36 | E-03 | Parcial / actualizada por B-37 | JSON formateado observado; verificar nombre de tool manual, rechazo sin log, prompt de scope y correlación episode/step. |
| B-37 | E-03 | Cerrada la lectura; residual abierto | Lectura 72c7d0e escrita; R-10.7/R-22.60, cofre parcial bloqueado y guard Held por verificar; flake en B-23. |
| B-38 | E-03 | Parcial | Forma neutral corregida con test; validar catálogo antes de enviar, error útil, fecha/link y reading list personal visible; B-27 antes de release. |
| B-39 | E-04 | Parcial / B-40 | Revisar timeout, Broker::caused, shape page_read, privacidad del historial y códigos not_found/page.none; hilo corregido por B-40. |
| B-40 | E-04 | Construida y observada parcialmente | Cuatro llamadas, cero reinicios; probar WebView lento, cancel real y quit; revisión de cambios pendiente. |
| B-41 | E-04 | Remediación prevista / verificación pendiente | Detalle de rechazo runtime no confiable: cercar y etiquetar según R-27b; no deducir cierre del plan P5b-1. |
| B-42 | E-04 | Parcial / B-43 corrige lugar | Probar cards bajo fold, intervalo, navegación, tab lento, markup, hash compuesto y documentación; aviso ocultos con B-44/45. |
| B-43 | E-04 | Observada parcialmente | Pack 0.2.1 corrige lugar y duplicados; verificar carrera de navegación, ids concurrentes, badge y cards restantes; revisar cambios. |
| B-44 | E-03 | Parcial / dependencia LIB-60/61 | R-02.94/95, R-22.54, R-10.7, R-02.42 y registro real; distinguir brechas host y biblioteca. |
| B-45 | E-03 | Construida / observación parcial B-46 | Envelope truncado y conteos removed; aviso al lado del paso depende LIB-61, no parche host divergente. |
| B-46 | E-04 | Observada parcialmente | Aviso hidden 10 en comando e historial; verificar >20, caracteres invisibles y turno real. |
| B-47 | E-04 | Construida / B-48 observa | Pack 0.2.2 corrige apertura, envelope del host, fallback de lugar; página aún puede mentir, pushState; revisión Codex de fixes pendiente. |
| B-48 | E-04 | Observada parcialmente | Pack 0.2.2 en página, 10 filas y avisos; probar spoof en WebView2, badge y campos extras; no certificar por jsdom. |
| B-49 | E-04 | Abierta / bloquea release | Worker mismo usuario; restricted token o AppContainer, pruebas negativas de acceso directo a stores, history y gate. |
| B-50 | E-04 | Cerrada en fuente | Fix ac19426 del watcher accessor; 1250 entradas sin dos errores; B-51 sigue abierto. |
| B-51 | E-04 | Abierta | Apply y popup: ofrecer destino con validación de origen y política sin quitar watcher. |
| B-52 | E-04 | Abierta P2 | Agregar ruido tracking prevention por sitio sin ocultar alertas reales. |
| B-53 | E-04 | Investigación P2 | React #418 una vez; reproducir tras B-50, separar fallo de sitio de scripts Casement. |
| B-54 | E-05 | Abierta | 6/25 cards iniciales; scroll o pack autorizado, cobertura verificable y estado desconocido si procede. |
| B-55 | E-02 | Abierta | Encolar --open hasta listo, preservar intención única y decidir foco del segundo arranque. |
| B-56 | E-13 | Bloqueo de build reportado | Coordinar dirty submodule specs y errores cmdAgentsLine/cmdAgentsUsage; pin limpio y pnpm build, sin afirmar que sigue roto hoy. |
| B-57 | E-07 | Abierta | LinkedIn: detalle, My Jobs, mensajes, notificaciones, perfil; priorizar flujos, no clonar identidad oficial. |
| B-58 | E-06 | Parcial | Import MBOX y clasificación ya construidos; tool job_mail, enlace a vacante; resto Takeout fuera de alcance inmediato. |
| B-59 | E-09 | Abierta externa | Separar tipos del clasificador jobsignals de jobstore en el shell de mensajería/shared; probar independencia de orden JSON y dependencias. |
| B-60 | E-06 | Abierta externa | Reglas del shell de mensajería: entrevistas/ATS/DKIM y falsos positivos; reimport actualiza clase, medir con corpus etiquetado. |
| B-61 | E-06 | Agrupa B-google-api / abierta | OAuth propio instalado, PKCE loopback, Gmail/Calendar/Drive read-only; sync Gmail incremental, dossier Drive y agenda; Takeout inicial, no discos montados. |
| B-62 | E-06 | Construida no observada | mail_run async y mitad de CPUs; demostrar UI responsiva, progreso y cancelación en datos reales. |
| B-63 | E-07 | Parcial | Hunter y perfiles web observados; escribir hallazgos solo con G3 y calendario tras B-61. |
| B-64 | E-04 | Bloqueada por plataforma / parcial | 403 capability_not_enabled; operador decide habilitar; regla de frases y filtro superpuesto corregido, no ampliar consentimiento automáticamente. |
| B-65 | E-04 | Parcial / riesgo de datos | Colector HttpsPost/consent registra cuerpos e imágenes; retención y redacción, integrar nuevo cliente Google; no confundir con tráfico WebView2. |
| B-66 | E-07 | Parcial / frontera E-09 | 493 hilos, 1928 mensajes guardados; 9 potencialmente truncados, índice 492/493; read-receipts son efecto externo, no P2P nuevo. |
| B-67 | E-02 | Abierta P2 | Toast/badge, routing, sign-in, resume y recuperación WebView; WNS/App URI no reproducibles, no copiar User-Agent. |
| B-68 | E-03 | Abierta / espera operador | Lectura spec 27a734d: pin, /sessions follow sin tarjeta, orquestador global, seams stand-in y router keyword; cerrar con spec real. |
| B-69 | E-07 | Parcial | 84 personas/89 InMail, 36 coincidencias de correo, 0 calendario; variantes nombre, no-InMail y Calendar B-61, con procedencia. |
| B-70 | E-08 | Parcial observada | 3815 posts con media; deduplicación; Direct va al shell de mensajería según B-73, fotos selladas y kb.json pendientes; verificar antes de desguardar. |
| B-71 | E-10 | Abierta | Snapshot deduplicado D:, SQLite backup consistente, manifiesto, byte-equal restore; destino, frecuencia, retención y B: por decidir. |
| B-72 | E-08 | Parcial / espera mandato | Vectores observados; watch/verification y tool solo tests; schedule por tarjeta, observe sin tarjeta, escritura protegida con tarjeta por run o política explícita válida. |
| B-73 | E-09 | Abierta / decisiones operador | Shared jobs, sellado, jev vs packs y platformknowledge; P2P del shell de mensajería; portar mail/Calendar/transcripción/recording con transición de propiedad. |
| B-74 | E-13 | Abierta / prioridad operador | Cristalizar Onvio→Agilize: 111 archivos y faltantes, excluir credenciales, carga solo por tarjeta; eliminar PowerShell permanente. |
| B-75 | E-09 | Bloqueada LIB-13 / evidencia parcial | L2L host, pairing y read con revocación; protocolo shared; no asumir que herramientas B-77/78 equivalen a integración completa. |
| B-76 | E-13 | Abierta | Taskfile único runner; adaptar workspace, build:worker, watchers y vitest después de PR #3. |
| B-77 | E-09 | Construida no observada con el shell de mensajería | ask_peer valida grant local antes de enviar; nueve tests; probar cero lumi.call sin scope y rechazo real. |
| B-78 | E-09 | Construida y observada parcialmente | Grant de 7 días sobrevivió reinicio; verificar expiración y revocación cuando llegue delivery C. |
| B-79 | E-01 | Abierta / Agilize | /vault sites títulos y hosts; sign-in solo por acto humano, sin valores para Lumi; decisión aviso con bug asociado. |
| B-80 | E-12 | Agrupada en B-88 | Observer ya recoge metadatos; mapa de rutas y job Agilize con sesión/permiso; nunca reproducir prueba de humanidad, gate separado. |
| B-81 | E-11 | Abierta / depende B-83 | Agente por app como borrador aceptado, role_version, scope y referencia cofre; no concede permisos; Agilize primero. |
| B-82 | E-03 | Abierta / orden explícito | Mover pin 28d3a46→b2666ff o posterior compatible; incluye d193134; tests/build y mano de escritorio sin scroll; después de Agilize, antes de B-83–85 y B-86. |
| B-83 | E-11 | Abierta / spec propuesta | Maker BLUEPRINT estricto; aceptar, versionar, recargar y rechazar archivo inválido; sin credenciales/grants. |
| B-84 | E-11 | Abierta / switch off | Harness scopes into_chat/delegate/copy_back removibles, PIN y untrusted; ADR Q-14.15, no tecleo de la mano de escritorio durante enlace. |
| B-85 | E-03 | Abierta P2 | Quick questions tras B-82 y orden B-83/84; idioma coherente con PanelHost.language y LIB-71. |
| B-86 | E-09 | Abierta / aparcada off | Tras B-82 habilitar Companion autorizado; QR/IP/puerto/código 9 caracteres solo nota efímera; máximo 5 intentos y pairing móvil. |
| B-87 | E-05 | Descubierta / agrupa bug | AWDE: abrir reclamación Manual y leer; Avaliar pide tarjeta, sin ejecución antes de aprobación; guardar enlaces/controles, diagnóstico propio. |
| B-88 | E-12 | Descubierta / spec compartida | CARE H-201/LIB-73; TED MD+JSON, laboratorio y pruebas deterministas; prohibición de challenge; informes D:/casement/apps/<app>/reports/ y EGM. |

**IDs inexistentes:** B-09 y B-12 se excluyen del denominador y no generan tarea. **Cierres explícitos:** B-03 (P2c), B-37 (lectura, no todos sus hallazgos), B-50 (fix del watcher), B-20 (causa externa). B-31 se mantiene como excepción histórica y se absorbe en remediación B-04 para release. B-23 y el bug de flake son un único trabajo de causa raíz. B-10/B-24, B-61/B-google-api, B-87/B-lumi-stops-at-gap y B-80/B-88 comparten entregable, no duplican estimación. No fusionar B-50 con B-51 como cierre: el popup Apply sigue sin resolver. No descartar B-15 hasta revisar los usos nuevos de las features.

### 9.4 Reconciliación de BUGS.md (10/10)

| ID de bug | Dueño / relación | Estado de fuente y done-signal |
|---|---|---|
| B-vault-flaky | E-01 / B-23, B-37 | Abierto; repetido 27/11 (2 en ~12 task test). Aislar lock/rutas temporales, hipótesis no probada; reproducir y verificar suite paralela sin reintentos como sustituto. |
| B-pack-deadline | E-04 / B-39–40 | Abierto; host.deadline tras restart, WebView no vivo inferido. Tab no live responde not_found antes de evaluar; probar en runtime real. |
| B-declare-all | E-03 / B-35, B-38, B-68 | Abierto; catálogo completo y cuatro llamadas en nota simple, selector causal inferido. Leer spec/02, medir selección y tool-calls irrelevantes. |
| B-locale-fixed | E-03 / B-85 | Abierto; PanelHost.language R-13.41, preferencia persistida es/pt/en; quick questions siguen el mismo idioma. |
| B-chat-overflow-x | E-03 / B-82 | Fix library 28d3a46 observado por la mano de escritorio PID 35648; cierre del operador pendiente, repetir tras mover pin. |
| B-vault-notice-silent | E-01 / B-79 | Abierto; open_offer descarta error. Operador decide si aviso existe; registrar error sin valores, si se conserva demostrar tarjeta en Agilize. |
| B-google-api | E-06 / B-61 | Abierto; cliente OAuth propio, scopes read-only, Gmail incremental, Drive API, Calendar tool, revocación visible; no depender de G: montado. |
| B-export-throttled | E-12 | Fix f59b75e construido, no probado. 429 de detalle incluso desbloqueado; espera 20/60/180/600 s, parada e índice, newest first; verificar límites y reanudación sin evasión. |
| B-vault-form-in-lumi | E-01 / LIB-72 | Aparcado por operador; WIP card no visible. Si se retoma: superficie separada del composer, no turno/estado de chat, 3 campos, vault directo, limpiar valores, confirmación Saved sin valores; no promover Edge password manager no probado. |
| B-lumi-stops-at-gap | E-05 / B-87 | Abierto; inspección DOM propia y diagnóstico, mapa persistente; abrir Manual y leer; control mutante exige gate; código nuevo se escala con evidencia. |

### 9.5 Orden de trabajo vigente y enlace a las olas

El orden P1a…P9 es la migración arquitectónica de la fuente (no confundir con prioridad P0/P1/P2). Los estados siguientes conservan los done-signals reportados, sin declarar nuevos cierres.

| Slice | Estado fuente | Épica / residual |
|---|---|---|
| P1a | done, workspace c1f75c6 observado | E-02/E-13; preservar CI/dependency test |
| P1b | done, worker de navegador y Job Object observados | E-02; quit con drain no observado |
| P1c | done, restart/backoff/quarantine observado | E-02; heartbeat perdido y suspend real pendientes |
| P2a | done, single instance y límite 512 MiB observado | E-02; foco segundo inicio y casement.toml pendientes |
| P2b | done, holders/idle/stop observado | E-02; conservar prueba tab independiente |
| P2c | done, simulación delay y copias separadas | E-02; B-03 regresión primer arranque real y error |
| P2d | parcial, tray/quit y 1119 ms observados | E-02; B-26 ST-14/ST-18 y hidden |
| P3a | done, 129 vacantes y tool paginada | E-07; B-27/B-28 y P6 siguen |
| P3b-1 | done, identidad dev y guard reportados | E-01/E-02; M-4 solo tests |
| P3b-2 | espera primer release autorizado | E-01/E-02; B-11/B-34, S-1…S-13, datos reales con aprobación |
| P4 | parcial, tool sin tab y turno ep-12 | E-03; reading list/card no dibujada |
| P5a | done, page host por IPC y ep-15 | E-04; B-39/40, shell page_read no ejercitado |
| P5b | P5b-1 done, listing observado; resto planned | E-04; folder/runtime loads/page-load counting y otros sitios |
| P5c | planned, gate/cards/sign-in | E-01/E-04; B-79 Agilize prioritario |
| P5d | planned, conversaciones durables ST-06 | E-03; B-17/B-18 |
| P5e | waits, host jobs Q10 item 4 | E-03/E-08; scheduler no concede permiso |
| P6 | planned | E-07; resto de `jobs` |
| P7 | waits Q-P2 (agenda como dominio) | E-06; OAuth/read tools/card, sin decidir dominio unilateralmente |
| P8 | planned | E-08; Instagram |
| P9 | planned | E-05; rounds/portal/34 sitios, después de vertical esencial |
| A1 | done 06f8f03 observado en turno/restart | E-03; auditoría completa aún B-17/B-18 |
| ST-02 | done a71dd37 | E-13; B-14–16 son residuales, no revertir limpieza |

Esperas globales Q-P1…Q-P7, H-188 y LIB-58 siguen vigentes según fuente. Los criterios originales de migración no se sustituyen por las fechas de §10. Si chocan, se revisa con el operador. Agilize funciona primero; B-82 luego B-83–B-85, B-86 después del pin, B-81 sobre maker. Para B-82 la fuente pide b2666ff o posterior, que incluye d193134: validar ancestry y compatibilidad, no retroceder literalmente a d193134. No promover features propuestas de spec como decisiones ya aceptadas.

## 10. Roadmap por olas

![Línea de tiempo propuesta W0–W6: contención, base estable y Agilize primero, descubrimiento, empleo, laboratorio CARE sin challenges, dominios y reconstrucción autorizada; hitos a 6 y 18 meses.](assets/casement-roadmap.svg)

*Figura 3. Ventanas objetivo indicativas; pueden moverse después de estimar capacidad y verificar dependencias. Son olas consolidadas de Casement, no reproducción literal de las olas AWDE originales.*

### 10.1 Plan de entregas

| Ola y ventana propuesta | Objetivo y alcance | Definición de hecho específica | Demostración en aplicación instalada |
|---|---|---|---|
| **W0 · nov–dic 2026** | Contención y baseline: E-01 (B-04), E-02 (B-33), E-04 (B-41 y regresiones graves), inventario spec, baseline de la mano de escritorio y contención B-49, medir flujos | escritura plaintext eliminada; plan de recuperación aprobado; riesgos críticos bloqueados; backlog reconciliado (hecho documental v2), sin confundir con implementación; baseline versionada | abrir cofre de prueba, verificar ausencia de secreto en superficies, rechazo auditado de acción/inyección; operador comprueba arranque y app real |
| **W1 · dic 2026–ene 2027** | Shell estable, contratos y auditoría: E-01, E-02, E-03/E-04 esenciales, E-13 Agilize y runner; pin B-82 solo después de Agilize | sesión/perfil inequívocos, startup y recuperación fiables, tool catalog acotado, episodios completos, packs protegidos y Apply controlado | iniciar desde `--open`, abrir LinkedIn y Agilize, operar una lectura y un rechazo, mostrar historial y captura real; reiniciar worker sin afectar pestaña; Agilize sign-in y flujo contable 111 archivos/faltantes con gate, previo a B-82 |
| **W2 · feb–mar 2027** | AWDE y navegador esencial: E-05, remediaciones E-04 | ciclo inspección–resolución–verificación–aprendizaje real; códigos de brecha y política; cobertura conocida y gates negativos | usuario pide una tarea en página no mapeada, Lumi la inspecciona y navega sin agente externo; ante acción mutante muestra tarjeta y permite cancelar |
| **W3 · abr 2027** | Empleo y Google: E-06, E-07, interfaz de E-09 para mensajería | importación idempotente; OAuth propio autorizado o dependencia explícitamente bloqueada, Gmail/Drive/Calendar por API, no simulado como conectado; hunter y vacantes con datos reales y procedencia; UI no se congela | importar Takeout, consentir Google real autorizado, sincronizar Gmail, traer archivo Drive al dossier y leer calendario, probar revocación, localizar vacantes y cruzar señales de correo/agenda, revisar resultado y cancelar operación larga |
| **W4 · may 2027** | CARE laboratorio y resiliencia: E-12 parte laboratorio, E-10, contratos E-09 | TED dual, fixture y prueba determinista, invalidación automática, backup restaurado; spec compartida revisada; condiciones de producción aún separadas y prueba negativa de challenge humano | mostrar descubrimiento registrado desde Casement, reproducir fixture offline, alterar fixture y ver bloqueo; restaurar en instalación aislada; piloto WhatsApp en el shell de mensajería coordinado, no en Casement |
| **W5 · jun–nov 2027** | Instagram y ecosistema: E-08, E-09, E-11 selectiva, E-13 | dominio editorial aislado, guardados completos según cobertura, desguardar/publicar bajo gate; Companion y pares revocables; ampliaciones contables únicamente tras vertical Agilize ya demostrada | leer y organizar guardados reales, verificar copia, cancelar/autorizar acción controlada; colaboración con el shell de mensajería sin compartir sesión y revocación; agente por aplicación seleccionado |
| **W6 · dic 2027–may 2028** | Reconstrucción autorizada y madurez: E-12 producción, E-10 y E-11 residual | al menos un adaptador certificado si existe permiso, equivalencia y ausencia de prueba humana/navegador; drift y desactivación; pruebas de seguridad y restauración; revisión de privacidad para piloto | mostrar operación aprobada con y sin página, comparar resultado en ámbito permitido, invalidar contrato ante cambio y volver a UI; si no hay permiso, demo de laboratorio y bloqueo documentado, no falso verde de producción |

**Precedencia operativa v2:** Agilize antes de B-82–B-85, conforme a rev 065. Ejecutar primero el mínimo de P5c, AWDE/gates y cristalización B-74 requerido por ese flujo, sin esperar el paquete entero W2; si no funciona, mantener bloqueada expansión de agentes/pin indicado y replanificar W1/W2. No postergar Agilize a W5. B-49 bloquea cualquier release aunque no bloquee toda prueba local. B-20 no es tarea activa de ninguna ola.

W0 no espera a que se complete todo el diseño. W1/W2 son el camino crítico hacia W3; E-10 puede avanzar en paralelo tras estabilizar el broker; CARE de laboratorio puede diseñarse en paralelo a W3 una vez E-04/E-05 permitan observación segura. El camino de producción CARE no bloquea valor cotidiano de Casement. Si Google OAuth depende de configuración o aprobación externa, W3 puede demostrar el flujo con importación y quedar parcialmente entregada, pero no declarar cerrado B-61. W5 no necesita implementar todos los agentes para validar Instagram.

### 10.2 Definición de hecho común (no negociable)

1. Contrato y diseño revisados mediante EGM, ADR actualizado si cambia una decisión, pin de spec compatible y trazabilidad E/B.
2. Cambio en rama con PR; máximo reportado: rama abierta 2 días y worktree 1 día. Descomponer entregables para respetarlo; Taskfile único ejecutor de comandos repetibles en el ciclo de desarrollo.
3. Pruebas unitarias, de contrato e integración pertinentes; casos negativos de autorización y aislamiento; sin CRITICAL/HIGH abiertos en el flujo entregado. Medir rendimiento según alcance.
4. Demostración en aplicación Windows instalada con datos reales autorizados para flujos de producto; laboratorio sin cuentas reales para CARE experimental. Cada entrega adjunta captura de pantalla real y redactada, más versión, pasos y evidencia; no se sustituye por mockup ni se filtra información privada.
5. Auditoría de decisiones y efectos, documentación y migraciones; recuperación, cancelación y rollback/desactivación cuando corresponda. Scripts temporales se retiran o se convierten en lógica probada de producto.
6. **Solo el operador declara verde**. Diferenciar `implementado`, `verificado técnicamente`, `demostrado` y `aceptado`; un test que pasa no prueba por sí solo funcionamiento real.

### 10.3 Gestión y replanificación

Antes de iniciar una ola, estimar capacidad real por entregable, dependencias externas y riesgos; registrar coste/tiempo esperado y real. No se aportaron velocidad, tamaño de equipo ni presupuesto, por lo que no es legítimo convertir ventanas en estimaciones de esfuerzo. Al cerrar cada PR, actualizar estados y métricas; al cerrar ola, revisar bloqueos y reestimar la siguiente. Una decisión de alcance nueva va al backlog y no interrumpe automáticamente el P0 activo. No abrir W6 de producción para compensar una brecha de W1.

## 11. Métricas, riesgos y preguntas abiertas

### 11.1 Métricas de éxito

Hay mediciones reportadas, no reproducidas en esta revisión: la mano de escritorio registra A=4, B=3, C=1, D=2 intervenciones; 1–2 s al crear pestaña, ventana 1119 ms en P2d, congelación de 80 s de /mail meaning antes del fix no observado. B-20 queda fuera de métricas de defectos de Casement por causa externa. La tasa de autonomía todavía carece de denominador de tareas elegibles. Los umbrales de esta tabla son **objetivos iniciales propuestos**, ajustables tras W0, salvo invariantes de seguridad.

| Métrica | Cómo medir de forma determinista | Objetivo propuesto |
|---|---|---|
| Penalidades de la mano de escritorio por clase | Registro de la mano de escritorio: A comando a Lumi desde fuera (4); B pulsar página (3); C descargas (1); D consultar estado (2). Total 10; conservar captura redactada, app, tarea, build y causa. | baseline 10; objetivo propuesto reducir penalidades por 100 tareas elegibles, por clase y severidad; sin objetivo numérico hasta medir denominador. |
| Tareas reales completadas sin agente externo | tareas elegibles completadas con postcondición / tareas elegibles intentadas, por app y caso; incluir fallos | ≥90% en conjunto de casos núcleo acordado para W3 |
| Tiempo de apertura usable | p50/p95 desde click hasta primer frame interactivo y captura no negra; distinguir cold/warm | p95 warm ≤1 s, cold baseline y mejora; calibrar por hardware |
| Reactividad de UI | latencia de input/pintado mientras importación y búsqueda; cancelación medida | p95 input→feedback ≤150 ms y sin congelación sostenida; cancelación visible ≤2 s |
| Resolución autónoma de brechas | brechas elegibles resueltas con evidencia / total elegible; separar bloqueos por política | ≥80% en fixtures + casos reales autorizados a W2 |
| Cobertura de extracción | elementos verificados / total conocido, o estado `desconocido`; registrar método | 100% en fixtures con total conocido; nunca inventar denominador real |
| Episodios auditables | turnos con ID, decisión, resultado y trazabilidad / turnos iniciados, incluidos rechazados | 100% |
| Efectos externos no confirmados | acciones mutantes externas ejecutadas sin aprobación válida | 0 (invariante; prueba negativa obligatoria) |
| Fuga de secretos y cruce de perfiles | hallazgos en tests de canary y accesos cruzados no autorizados | 0 (invariante, no garantía de ausencia de incidentes) |
| Calidad clasificador empleo | precisión/recall por clase, abstención, corpus etiquetado congelado | superar baseline W0 sin forzar reducción de abstención a costa de precisión |
| CARE reproducibilidad | contratos verificados con prueba + evidencia / total marcado verificado | 100%; medir además intentos, invalidados y drift |
| Restaurabilidad | restauraciones exitosas / ejercicios; RPO/RTO medidos | 100% en ejercicios; objetivos de tiempo/pérdida a fijar en W0/W4 |
| Uso del operador | tareas reales semanales, tiempo ahorrado frente a baseline, interrupciones | crecimiento de valor; establecer objetivo tras observar dos ciclos de trabajo |

**Autonomía sin incentivos perversos:** penalidades cuentan intervenciones externas necesarias, no confirmaciones humanas, CAPTCHA, consentimiento OAuth ni bloqueos de política legítimos. Las clases son las definidas por el operador; una tarea puede acumular varias penalidades. Mostrar también total de tareas, abandonos, bloqueos legítimos, periodo y versión; no deduplicar capturas de eventos distintos ni equiparar 10 penalidades con 10 tareas. Cada evento contiene evidencia redactada y un vínculo al episodio; las causas recurrentes se cristalizan en producto. B-87 apunta a la clase B, no promete eliminarla completa.

Muestras pequeñas se reportan con numerador y denominador, versión, hardware, fecha y conjunto de pruebas. No extrapolar de un único operador a mercado. No usar número de agentes, endpoints o tokens como métrica principal. Toda métrica recurrente reside en código de aplicación o instrumentación formal validada, no cálculos ad hoc del agente.

### 11.2 Riesgos principales

| Riesgo | Impacto / probabilidad inicial | Mitigación y señal de escalada |
|---|---|---|
| Exposición de recuperación o builds antiguas | crítico / no cuantificada | W0; detener flujos inseguros, investigar copias; no continuar con datos reales si no se contiene |
| Dependencia de sitios no estables y políticas cambiantes | alto / alta (estimación) | API oficial primero, evidencia versionada, fallback UI permitido; bloqueo al cambiar contrato |
| Divergencia de Lumi compartido | alto / media | matriz de conformidad, spec pin, ADR y revisión entre hosts; detener promoción incompatible |
| Duplicación de AWDE, CARE y el dominio de navegador | alto / media | separar objetivos, contratos y propiedad; compartir evidencia; evitar motor nuevo sin caso real |
| Complejidad de dominios y permisos | alto / media | activación perezosa y mínimo privilegio; probar aislamiento de OS, no confiar solo en Job Object |
| Lentitud por datos, modelos o Windows | medio-alto / alta (síntomas) | medir por fase, background cancelable, límites, análisis de indexador sin cambios automáticos |
| Uso de datos personales sin finalidad o transferencia evaluada | alto / no cuantificada | inventario, minimización, evaluación jurídica, bloqueos de salida; no ampliar piloto antes de revisión |
| CARE sobre datos o servicios no autorizados | alto / media | laboratorio aislado, gate de promoción separado; suspender si términos o sesión no claros |
| Scope creep y backlog incompleto | alto / alta | 86 filas y 10 bugs conciliados; controlar nuevas revisiones, P0 primero, un flujo vertical por ola, ratificación del operador |
| Dependencia de un operador para aceptar | medio / alta | demos pequeñas, checklist y evidencia; no delegar la decisión de verde al LLM |

### 11.3 Registro de preguntas abiertas (sin bloquear la redacción)

| ID | Pregunta / decisión pendiente | Dueño propuesto y fecha límite lógica | Supuesto mientras tanto |
|---|---|---|---|
| Q01 | ¿Qué ADRs y límites están realmente implementados? ¿Cuál es la versión de spec? | ingeniería + operador, W0 | arquitectura declarada, no certificada |
| Q02 | ¿Qué cambios posteriores a rev 065 y qué estados puede ratificar el operador? | operador, cada ola | 86 filas y 10 bugs reconciliados en v2; no se declara verde |
| Q03 | ¿Existe archivo/copia sincronizada de palabras de recuperación? | seguridad + operador, W0 | posible exposición; no rotar/borrar sin autorización |
| Q04 | ¿Qué identidad de proceso, ACL y límites aplican a workers? | arquitectura, W1 | Job Object no prueba aislamiento |
| Q05 | ¿Semántica original R0–R4/RX, 24 criterios AWDE y olas? | propietario de spec, antes de W2 | matriz provisional conservadora |
| Q06 | ¿Scoping y revocación OAuth Google, configuración del cliente y aprobación? | operador + ingeniería, W3 | Takeout es vía actual; OAuth no prometido como existente |
| Q07 | ¿Qué operaciones LinkedIn de mensajes pertenecen al shell de mensajería vs. referencia de empleo? | dueños de hosts, antes de W3/W5 | P2P en el shell de mensajería; no duplicar dominio |
| Q08 | ¿Qué sesión ejecuta una llamada CARE sin página y cómo se determina lectura/escritura? | seguridad + spec Lumi, antes de promoción W6 | sesión explícita, mutación elegible exige gate, desconocido bloqueado; prueba humana/navegador excluida siempre |
| Q09 | ¿Quién revisa condiciones del sitio, API oficial y no circunvención? | operador + revisión jurídica/técnica, antes de captura o llamada que lo requiera | preferir oficial; sin autorización, laboratorio únicamente |
| Q10 | ¿Qué ve el usuario durante observación, reconstrucción, replay y ejecución? | producto + seguridad, W4 | indicador de captura, control de pausa, informe y tarjeta si aplica |
| Q11 | ¿Cómo se capturan señales de WebView2 sin secretos y qué cobertura es técnicamente viable? | ingeniería CARE, W4 | no asumir captura completa ni instrumentación ya disponible |
| Q12 | ¿Retención, roles LGPD, regiones de proveedores, RPO/RTO y datos permitidos en dossiers? | operador + privacidad, W0/W4 antes de ampliar | local y mínimo, sin nuevos envíos innecesarios |
| Q13 | ¿Capacidad, presupuesto y velocidad de entrega reales? | operador, cada ola | ventanas indicativas; sin estimación inventada |
| Q14 | ¿Cuándo se abre a terceros y qué criterios de soporte/privacidad exige? | producto, W6 | uso exclusivo del operador hasta aprobación |
| Q15 | ¿Home se reemplaza o conserva al abrir tile B-22 y qué paridad host de B-67 priorizar? | producto, W1/W3 | conservar decisión; priorizar flujos, no prometer clon completo |

Otras decisiones explícitas: Q-P1…Q-P7 de diseño (incluye agenda como dominio Q-P2), H-188/LIB-58, host jobs Q10, LIB-13 para L2L y Q-25.1…Q-25.8 para relay, Q-14.15 para harness, Q-26.73…77 para agentes, B-73 shared/jobs/sellado/jev/platformknowledge, B-72 ritmo/threshold/mandato, aviso de cofre de Agilize, P3b-2 al primer release y destino/cobertura de backup B-71. No resolverlas unilateralmente.

## 12. Glosario

| Término | Definición en Casement |
|---|---|
| Aplicación / tile | entrada de Home que abre una plataforma o experiencia; pertenece como máximo a un dominio |
| Perfil / sesión | almacenamiento WebView2 aislado por aplicación / identidad de acceso activa; no son un dominio |
| Shell | proceso `casement.exe`, interfaz y servicios centrales |
| Dominio / bounded context | frontera de reglas, modelos, datos y contratos de negocio |
| Runtime / worker | proceso bajo demanda `casement-worker.exe --domain=<id>` sin ventana |
| Contrato / envelope | operación, eventos y tipos versionados / envoltura IPC con metadatos de protocolo |
| Supervisor | responsable de vida, límites, heartbeat y reinicio de runtimes |
| Broker | propietario de archivos de DB de dominio; acceso mediante operaciones autorizadas |
| Page Host | dueño de pestañas y ejecución de packs en WebView2 |
| Pack | script de página protegido, versionado y con ámbito definido |
| Lumi | asistente compartido y orquestador de capacidades; sujeto a especificación común |
| Episodio | unidad auditable de un turno o tarea, incluso si se rechaza |
| Gate / tarjeta nativa | validación de política / interfaz privilegiada para confirmar una acción concreta |
| AWDE | Autonomous Web Discovery Engine, capacidad de resolver brechas de página y verificar acciones |
| Site Knowledge Graph | registro estructurado de rutas, plantillas, controles y evidencias vigentes |
| CARE | Continuous Application Reconstruction Engine, aprendizaje y reconstrucción a partir de evidencia verificable |
| TED | Technical Evidence Document, registro Markdown+JSON de un descubrimiento |
| Replay / equivalencia | reproducción controlada de un contrato y comparación determinista con evidencia de referencia |
| Drift | cambio que invalida evidencia o comportamiento previamente verificado |
| Lumi-to-Lumi | cooperación entre hosts mediante operaciones y permisos explícitos |
| Companion | acceso móvil local emparejado y sujeto a autorizaciones |
| Determinism first | decisiones verificables y reglas en código; interpretación no determinista bajo contratos |
| Cristalización | convertir solución temporal validada en capacidad formal, versionada y probada de la aplicación |
| EGM | Elephant-Goldfish Model; síntesis amplia seguida de revisiones focalizadas independientes |
| ADR | Architecture Decision Record, registro de una decisión y su justificación |
| Verde | aceptación explícita del operador con evidencia en la aplicación real |

## 13. Referencias internas por verificar

- el diseño de unificación anterior (retirado de este repositorio), `platform-architecture` (21/11/2026), `agenda-agent-and-audit`, `stored-identity`, `packs-and-page-scripts`, `gate-cards-and-sign-in`, `app-page-scripts`; lecturas de conformidad Lumi.
- ADR 0001–0006; `docs/BACKLOG.md` rev 065 (86 filas B-01…B-88, sin B-09 ni B-12), `docs/BUGS.md` (10 bugs); H-201 y LIB-73 para CARE compartido. Fuentes textuales leídas en esta versión; no cotejadas con checkout.
- Especificación `inovacc-shared/specs/lumi/`, referencias CARE `spec/26 §25.4, §25.5, §26, §29.2, §29.6, §29.7 y §31 (propuesta)` según el operador.
- Fuentes primarias: primera entrega de estado y segunda entrega con BACKLOG rev 065, BUGS y cuatro correcciones, 27/11/2026; VISION v1 como base editorial; no se verificaron las rutas reales de estos documentos. Al integrar este archivo, reemplazar nombres por enlaces relativos comprobados y fijar revisión/commit de referencia.
- Referencia externa acotada: texto compilado oficial de LGPD enlazado en §8.2. No se realizó una auditoría legal ni de seguridad.

## 14. Revisión Goldfish (EGM) — segunda iteración

**Elephant:** se conservó la visión v1 y sus doce apartados, releyendo las dos fuentes nuevas completas. Se extrajeron los IDs de ambas tablas y se contrastaron con los dueños primarios y estados; se revisaron las secciones afectadas y la coherencia de roadmap, referencias, imágenes y límites de seguridad. Cuatro lecturas focalizadas se simularon por separado; no son revisores externos ni auditoría independiente del código. Severidad crítica = seguridad/veracidad, alta = bloquea entrega, media = precisión/alcance, baja = edición.

| Lectura | Hallazgo y severidad | Resolución en v2 |
|---|---|---|
| G1 comprensión | Alta: exportación sin pantalla confundida con cliente sin WebView; tráfico host confundido con observer de páginas. | §§6–7 separan fetch de la página, metadata observer y outbound; no afirmar captura completa. |
| G1 comprensión | Alta: build fix y evidencia real confundidos; Companion aparcado, worker de navegador sí observado. | Estados diferenciados §§0,6,9; pin y dependencias conservados. |
| G2 arquitectura | Crítica: broker no aísla worker del mismo usuario; Job Object no sandbox. | B-49 en E-04, pruebas OS negativas y bloqueo release §§6,8–10. |
| G2 arquitectura | Crítica: una tarjeta no puede volver elegible un challenge humano; certificación no es permiso. | §7.4 exclusión, fixture negativo y caso ChatGPT; §8 amenaza, §10 gate. |
| G2 arquitectura | Alta: store sin sellar, archivos B: y cuerpos outbound cambian amenaza de datos. | §8.1, B-27/B-65/B-71, decisiones antes de release. |
| G3 implementación | Alta: filas faltantes, cierres falsos y duplicación entre bugs y backlog. | §9: 86/86 IDs únicos y 10/10 bugs, B-09/B-12 excluidos, estados y criterios fila por fila, fusiones explícitas. |
| G3 implementación | Alta: prioridad Agilize y orden pin, agenda y peer pendientes se perdían en olas. | §9.5 y §10 precedencia, espera LIB-13/Q-P2/host jobs, Agilize antes de expansión. |
| G3 implementación | Alta: B-20 externo y 429 no bloqueo de pantalla; no reabrir diagnóstico superado. | cierres y estado fix no probado §9; limitación y no evasión §§7,8. |
| G4 simplicidad | Alta: número de penalidades sin denominador podía convertirse en tasa inventada o presión para saltar gates. | §11 A4/B3/C1/D2, 10 eventos, denominador pendiente, excluir actos humanos obligatorios. |
| G4 simplicidad | Media: maker, CARE y paridad podrían desplazar flujo real Agilize. | W0–W2 vertical Agilize mínimo; B-81 sobre maker, W4 laboratorio y W6 producción condicional. |

**Resultado EGM:** resueltos los defectos documentales identificados; las pruebas, decisiones de operador y dependencias externas permanecen pendientes según cada fila. No se ha declarado verde ningún cambio de producto. Verificación automática del entregable: cobertura exacta de los IDs numerados de rev 065 y de los diez bugs, referencias de imágenes existentes y bloques Mermaid balanceados; no equivale a renderizar Mermaid ni a ejecutar tests de Casement.

## 15. Cambios respecto a la versión 1

| Tema | Versión 1 | Versión 2 |
|---|---|---|
| Fuente y cobertura | resumen y 21 IDs por conciliar | BACKLOG rev 065 y BUGS íntegros; 86 filas y 10 bugs asignados; B-09/B-12 inexistentes |
| B-20 | investigar Windows Search | cerrado por causa externa: Search desactivado y luego indexador de contenido de un daemon identificado |
| Arquitectura | aislamiento de worker no demostrado | B-49 confirma mismo usuario y acceso directo potencial; sandbox OS antes de release |
| CARE | promoción condicional de llamadas | exclusión absoluta de prueba humana/navegador, caso ChatGPT sentinel, prueba negativa; no confundir metadata observer con captura completa |
| Exportación | hipótesis de pantalla bloqueada | causa HTTP 429 observada incluso desbloqueado; f59b75e construido no probado |
| Google | importación y OAuth genérico | scopes read-only Gmail/Drive/Calendar, incremental, API de dossier y revocación, Takeout inicial |
| Autonomía | objetivos sin baseline | penalidades de la mano de escritorio A4/B3/C1/D2 (10), denominador pendiente y actos humanos legítimos excluidos |
| Plan | Agilize principalmente en W5 | vertical Agilize primero; orden B-82–85 y B-86, dependencias P1a–P9 explícitas |
| Seguridad y datos | ruta D: genérica | B: media, store no sellado temporal, outbound retención y worker OS |
| Bugs | nueve menciones genéricas | diez IDs exactos, incluyendo pack deadline, estado overflow y formulario aparcado |
| Imágenes | ventana conceptual, mapa, timeline | ventana conceptual conservada; mapa y timeline actualizados con B-49, prioridad Agilize y elegibilidad CARE |

**Decisiones editoriales y límites:** se conservan los 13 IDs de épicas y los horizontes v1, ajustando dueños y prioridades sin alterar archivos del repositorio. B-20 se cierra documentalmente por mandato; no se afirma haber editado BACKLOG.md. La matriz R0–R4/RX continúa provisional, pues no se recibió el texto original completo de AWDE; §31 de spec/26 se trata como propuesta normativa reportada, mientras la exclusión CARE es instrucción explícita del operador. La arquitectura objetivo, metas cuantitativas y calendario son propuestas sin estimación de capacidad. No se ejecutaron tests, no se comprobó el checkout ni se revisaron condiciones de uso concretas. La aceptación final es del operador.
