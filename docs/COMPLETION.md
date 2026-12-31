# Casement: lo hecho y lo que falta

<!-- rev:015 (RFC 3339) 2026-12-31T00:26:57Z -->

**Dónde está el trabajo:** Lumi 3.0 dentro de Casement. En `main`: las imágenes adjuntas (C-05), las aplicaciones con `@` (C-07) y los arreglos que pidió la corrida en una máquina limpia. En verificación en otra máquina, juntas en un solo cambio: la primera parte de los agentes (C-08), leer pestañas por su número y la respuesta que no deja archivo. Lo siguiente: crear y borrar agentes, y el arranque desde la línea de comandos. La voz (C-06) espera a la librería.

## Request

2026-12-24: Lumi 3.0 implementado y funcionando en Casement. 2026-12-30: las pruebas se hacen en otra máquina y sus fallos vuelven aquí para corregirse.

## Rules

Una línea se tacha solo cuando terminó, con su evidencia. Una línea del operador se tacha solo con su palabra. Lo que dice una máquina es un hecho, no un veredicto. El detalle vive en `BUGS.md` y `BACKLOG.md`; aquí solo se cita.

## Done line

Las líneas de *Lumi 3.0* y de *Instalación y prueba* tachadas, `task check` con exit 0 en `main`, y el operador ha dicho que funciona.

## Assumptions

- 2026-12-30: "implementado" son las piezas que el panel 3.0 ya sabe dibujar y Casement todavía no le da.

## Lumi 3.0

- [x] ~~**C-01 · BACKLOG B-150** (agent) `casement serve` abre la ventana y los demás son clientes, partes 1 y 2 — done-signal: incorporado a `main`~~ — done 2026-12-24 (self-verified (same-model))
- [x] ~~**C-02 · new** (agent) los errores se dicen con una frase y la pestaña cerrada cuenta lo que llegó — done-signal: `codeLabel` conectado~~ — done 2026-12-30: PR 138, `task check` exit 0 (self-verified (same-model); Codex: revisión)
- [x] ~~**C-03 · new** (agent) las fuentes de cada respuesta: páginas y correos leídos — done-signal: `references` y `openSource` conectados~~ — done 2026-12-30: PR 139, `task check` exit 0 (self-verified (same-model); Codex: revisión); no visto en una ventana
- [x] ~~**C-13 · BUGS B-lumi-gate-says-active-without-a-pin** (agent) el PIN de las aprobaciones es el del bloqueo, y Lumi sabe si está puesto — done-signal: sin PIN, o con uno anterior de menos de 6 dígitos, el motor recibe que no hay aprobación~~ — done 2026-12-30: `task check` exit 0 (self-verified (same-model); Codex: revisión); no visto en una ventana
- [x] ~~**C-04 · new** (agent) las aprobaciones — done-signal: `approvals` conectado y una decisión sobre una tarjeta vieja se rechaza~~ — done 2026-12-30: la primera tarjeta cambia la programación; `task check` exit 0 (self-verified (same-model); Codex: revisión sin hallazgos); no visto en una ventana
- [x] ~~**C-05 · new** (agent) las imágenes adjuntas — done-signal: `attachments` conectado con su límite de tamaño~~ — done 2026-12-30: PR 144, `task check` exit 0 en otra máquina (self-verified (same-model); Codex: revisión, dos hallazgos aplicados); no visto en una ventana
- [!] **C-06 · new** (agent) la voz, sin guardar el audio — done-signal: `voice` conectado — bloqueado por: la librería de Lumi no puede registrar la salida del audio cuando todavía no hay una pregunta guardada; pedido a su repositorio el 2026-12-30
- [x] ~~**C-07 · new** (agent) las menciones con @ — done-signal: `mentions` conectado~~ — done 2026-12-30: PR 144, `task check` exit 0 en otra máquina (self-verified (same-model); Codex: revisión); ofrece las aplicaciones de Casement, no personas; no visto en una ventana
- [~] **C-08 · agente.** Los agentes en el panel. Primera parte escrita, sin compilar: `/team` lista los cinco (correo, Instagram, `hunter`, otros Lumi, páginas web) con lo que hacen, si trabajan, están parados o archivados, y sus trabajos con la última corrida; `/team archive` y `/team enable`. Archivado: ni instrucción ni herramientas en el turno, llamada rechazada también a mitad de un turno, trabajos sin correr; al volver no recupera lo vencido. Un trabajo ya empezado termina antes de su siguiente paso. Falta: compilarla, verla en una ventana, y la segunda parte, crear y borrar agentes.
- [x] ~~**C-12 · new** (agent) fuentes también para los demás lectores — done-signal: cada lector deja su fuente~~ — done 2026-12-30: correos buscados, ChatGPT, consultas, documentos de repositorios, expedientes, publicaciones y páginas; `task check` exit 0 (self-verified (same-model); Codex: revisión, dos hallazgos aplicados); no visto en una ventana

## Instalación y prueba

- [x] ~~**C-09 · BUGS B-install-says-late-that-ffmpeg-is-missing, B-install-leaves-out-the-ffmpeg-libraries** (agent) la instalación avisa al principio de lo que falta y copia las librerías — done-signal: `task install` exit 0 con las cuatro librerías junto al programa~~ — done 2026-12-30: PR 140, `task install ROOT=<carpeta>` exit 0 en 30 min, dos programas y cuatro librerías en `bin` (self-verified (same-model); Codex: revisión); no abierto
- [~] **C-10 · new** (agent) Casement abierto en una máquina virtual limpia — done-signal: informe con capturas — since 2026-12-30T18:45:00Z: se está compilando. 2026-12-30, sin red, versión `63b2ec7`, según quien la corrió: ventana en 45 s, el segundo arranque se unió al primero, los tres temas cambiaron y `/quit` no dejó procesos; con red: se abrieron ocho aplicaciones, seis con su página y dos en blanco (Gmail, Kimi), y `/app close qwen` no respondió. Nueve filas en `BUGS.md`; falta la corrida con los arreglos
- [!] **C-11 · new** (agent) mirar el panel de Lumi en una ventana, claro y oscuro — done-signal: capturas — blocked by C-10

## Operator

- [ ] **C-20 · BACKLOG B-142** (operator) iniciar sesión en Claude, Kimi y Qwen dentro de Casement — done-signal: las tres con sesión
- [ ] **C-21 · BACKLOG B-151** (operator) revisar el refinamiento antes de que salga de él un plan — done-signal: su respuesta
- [ ] **C-22 · new** (operator) poner o renovar el PIN con `/lock pin`, de 6 a 12 dígitos — done-signal: el PIN puesto — cuando C-04 esté instalado

## Out of complete

- El panel a página completa: no mientras las pestañas sean ventanas nativas.
- Los pedidos de `BACKLOG.md` y los fallos de `BUGS.md` que ninguna línea de arriba cita.
