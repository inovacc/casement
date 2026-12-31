# Casement: lo hecho y lo que falta

<!-- rev:028 (RFC 3339) 2026-12-31T17:05:31Z -->

**Dónde está el trabajo:** Lumi 3.0 dentro de Casement. En `main`: las imágenes adjuntas (C-05), las aplicaciones con `@` (C-07), los agentes, también crearlos y borrarlos (C-08), la voz sin una grabación real (C-06), el arranque desde la línea de comandos, leer pestañas por su número, las pestañas que nadie usa se duermen (C-23), el clic derecho y su cita aparte de las palabras de la persona (C-24), lo que se escribe en un formulario no se guarda (C-25), las entradas provisionales del cofre (C-27) y el campo que solo rellena la persona, desde el panel (C-26). También ese campo desde el teléfono, apagado hasta que se prueben sus casos, y una orden que solo dice "la tengo" cuando Casement la tiene (PR 157). El inventario del correo está en `main` y no se ha corrido sobre el archivo real (C-28). El arranque en frío abría un Casement por cada orden que llegaba; corregido en `main` (PR 159), sin verlo en una máquina limpia. Escribiéndose: los correos de Outlook de unas fechas, como archivos (C-29). En marcha: las pruebas en una máquina limpia; vistas ahí las pestañas que se duermen (C-23) y la entrada provisional del cofre (C-27); el clic derecho (C-24) y el campo que solo rellena la persona (C-26), todavía no.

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
- [~] **C-06 · new** (agent) la voz, sin guardar el audio — done-signal: se habla en el panel y las palabras quedan en la caja del mensaje, vistas en una ventana — since 2026-12-30. En `main`: PR 149, `task check` exit 0 en otra máquina (`2166b83`; Codex: revisión); ninguna grabación real enviada, no vista en una ventana.
- [x] ~~**C-07 · new** (agent) las menciones con @ — done-signal: `mentions` conectado~~ — done 2026-12-30: PR 144, `task check` exit 0 en otra máquina (self-verified (same-model); Codex: revisión); ofrece las aplicaciones de Casement, no personas; no visto en una ventana
- [~] **C-08 · new** (agent) los agentes en el panel — done-signal: se listan, se archivan, se crean y se borran, vistos en una ventana — since 2026-12-30. Primera parte en `main`: PR 145, `task check` exit 0 en otra máquina (self-verified (same-model); Codex: revisión); no vista en una ventana. Segunda parte en `main`: PR 148, `task check` exit 0 en otra máquina (`a21fc27`; Codex: revisión de `00c12ea`); no vista en una ventana: `/team create` y `/team delete`; el nombre de un agente borrado no se vuelve a usar. Fuera a propósito: que Lumi cree agentes por su cuenta (lo leído en una página o un correo quedaría como instrucción), los trabajos programados de los agentes creados y editarlos.. 2026-12-31, tercera parte en `feat/agents-live` (`BACKLOG.md` B-161): la sección que dice qué hace cada agente, desde cuándo, lo último que hizo y cuándo le toca; falta verla en una ventana
- [x] ~~**C-12 · new** (agent) fuentes también para los demás lectores — done-signal: cada lector deja su fuente~~ — done 2026-12-30: correos buscados, ChatGPT, consultas, documentos de repositorios, expedientes, publicaciones y páginas; `task check` exit 0 (self-verified (same-model); Codex: revisión, dos hallazgos aplicados); no visto en una ventana

## Instalación y prueba

- [x] ~~**C-09 · BUGS B-install-says-late-that-ffmpeg-is-missing, B-install-leaves-out-the-ffmpeg-libraries** (agent) la instalación avisa al principio de lo que falta y copia las librerías — done-signal: `task install` exit 0 con las cuatro librerías junto al programa~~ — done 2026-12-30: PR 140, `task install ROOT=<carpeta>` exit 0 en 30 min, dos programas y cuatro librerías en `bin` (self-verified (same-model); Codex: revisión); no abierto
- [~] **C-10 · new** (agent) Casement abierto en una máquina virtual limpia — done-signal: informe con capturas — since 2026-12-30T18:45:00Z: se está compilando. 2026-12-30, sin red, versión `63b2ec7`, según quien la corrió: ventana en 45 s, el segundo arranque se unió al primero, los tres temas cambiaron y `/quit` no dejó procesos; con red: se abrieron ocho aplicaciones, seis con su página y dos en blanco (Gmail, Kimi), y `/app close qwen` no respondió. Nueve filas en `BUGS.md`; falta la corrida con los arreglos
- [!] **C-11 · new** (agent) mirar el panel de Lumi en una ventana, claro y oscuro — done-signal: capturas — blocked by C-10

## Operator

- [ ] **C-20 · BACKLOG B-142** (operator) iniciar sesión en Claude, Kimi y Qwen dentro de Casement — done-signal: las tres con sesión
- [ ] **C-21 · BACKLOG B-151** (operator) revisar el refinamiento antes de que salga de él un plan — done-signal: su respuesta
- [ ] **C-22 · new** (operator) poner o renovar el PIN con `/lock pin`, de 6 a 12 dígitos — done-signal: el PIN puesto — cuando C-04 esté instalado
- [~] **C-23 · BACKLOG B-156** (agent) las pestañas que nadie usa se duermen y después cierran su página, y vuelven al usarlas — done-signal: en la máquina limpia una pestaña se duerme, baja la memoria, despierta al leerla o al pulsarla, y lo escrito en una página no se pierde — PR 150. 2026-12-31, `cbfa994` en una máquina limpia, según quien la corrió: cuatro pestañas dormidas a los 90 s y dos con la página cerrada a los 215 s, de 1901 a 1381 MiB; una despertó al leerla y otra al pulsarla; la que tenía un texto escrito siguió dormida y no se cerró. `c0b8ae6`, máquina sin sonido: un vídeo que se reproducía se durmió a los 67 s (BUGS B-video-put-to-sleep-while-it-plays), corregido; falta verlo
- [ ] **C-24 · BACKLOG B-158** (agent) el clic derecho de cualquier página trae las herramientas de Casement: enviar a Lumi, copiar referencia, copiar para una IA, copiar para Teams — done-signal: en la máquina limpia el grupo sale sobre un texto marcado, un enlace y la página, cada copia pegada lleva el texto y su origen, y Lumi muestra la cita sin enviarla — PR 151; la cita aparte de las palabras de la persona, PR 152. 2026-12-31, `c0b8ae6` en una máquina limpia, según quien la corrió: sobre un texto marcado sale el grupo con sus cuatro herramientas, las tres copias llevan el texto y su origen, y Lumi muestra la cita, sin enviarla, y la quita. Falta: un enlace, la página sin nada marcado y el panel plegado, que esa corrida no pudo decir
- [ ] **C-25 · BUGS B-typed-access-code-kept-with-the-calls** (agent) lo que una persona escribe en el formulario de una página no queda guardado con las llamadas — done-signal: un formulario enviado se ve en `/calls show` con los nombres de sus campos y sin ningún valor
- [ ] **C-26 · BACKLOG B-159** (agent) la persona escribe un dato sensible o un código de un solo uso en Casement o en el teléfono, llega al campo de la página y no queda en ningún archivo; escrito desde el panel (`/tab ask`) y desde el teléfono (`/companion values on`, apagado), sin verlo en una ventana — done-signal: el de B-159 y los casos C-26.92-1 a -5 de la especificación
- [ ] **C-27 · BACKLOG B-160** (agent) `/vault draft` crea en el cofre la entrada de cada sitio con valores inventados que la persona cambia después — done-signal: el de B-160. 2026-12-31, `cbfa994` en una máquina limpia, según quien la corrió: la entrada se creó, se guardó con dos valores inventados, `/vault` la listó sin valores y una segunda vez no la cambió
- [ ] **C-28 · BACKLOG B-152** (agent) `/mail inventory` escribe en un archivo quién escribe y a qué sitios enlaza el correo de unas fechas — done-signal: el de B-152, sobre el archivo real — PR 158
- [ ] **C-29 · BUGS B-no-delivery-of-chats-and-mail-by-date-range** (agent) `/mail save @outlook --since` deja en una carpeta los correos de unas fechas como archivos con su índice — done-signal: en el Outlook con sesión, los archivos de un día son los mensajes de ese día, el índice nombra los que faltan y por qué, y la misma línea otra vez no guarda ninguno de nuevo

## Out of complete

- El panel a página completa: no mientras las pestañas sean ventanas nativas.
- Los pedidos de `BACKLOG.md` y los fallos de `BUGS.md` que ninguna línea de arriba cita.
