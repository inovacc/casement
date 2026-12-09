Pedido de handoff a Codex (2026-12-08)

El mensaje anterior te llegó cortado (la mano de escritorio perdió el foco a mitad de la escritura). Este es el pedido completo.

Estaciona lo que estés haciendo (deja el árbol en un estado seguro, sin borrar ni revertir nada) y escribe un handoff
MUY detallado para que la sesión de Claude "casement" continúe el trabajo.

Archivo de salida: B:\platform\inovacc\casement\docs\handoff\2026-12-08-codex-handoff.md

Contenido:

1. Cronología de todo lo que ocurrió hoy, en orden, incluyendo cada instrucción del operador (texto literal donde lo tengas).
2. Los repositorios que el operador te pasó y para qué sirve cada uno en este trabajo.
3. Cada archivo creado o modificado, con ruta, qué cambió y por qué. Incluye lo no commiteado en el checkout de main
   (docs/BACKLOG.md, docs/BUGS.md, src-tauri/src/lib.rs, src-tauri/src/tabs.rs, src/lumi.tsx, src-tauri/src/jira_rovo.rs,
   docs/designs/atlassian-rovo-casement.md, docs/analysis/) y lo que hay en el worktree
   B:\platform\worktrees\inovacc_casement_jira-rovo-extension. Di cuál de los dos lugares tiene la versión vigente de cada archivo.
4. Comandos ejecutados y lo que devolvieron (builds, tests, tasks, el gestor de repositorios, git), con lo que falló y por qué.
5. Decisiones tomadas y su razón.
6. Lo que leíste o analizaste dentro de Casement, en la aplicación ChatGPT, proyecto "Casement": qué documentación hay allí,
   qué conversaciones consultaste y qué sacaste de cada una.
7. Estado exacto en este momento: qué está a medias, qué está probado (con qué comando o captura) y qué NO está probado.
8. Procesos que dejaste vivos (task run:dev, terminales en segundo plano, casement.exe con su PID y su CARGO_TARGET_DIR)
   y si hay que cerrarlos o conservarlos; el borrador de Lumi que mencionas y qué contiene.
9. Ramas, worktrees, PRs y commits tocados.
10. El objetivo ("goal") que estabas persiguiendo, cuánto falta y los próximos pasos concretos en orden.
11. Dudas abiertas y bloqueos.

Cita rutas archivo:línea y salidas de comandos; no resumas de memoria. Cuando termines, responde solo con la ruta del archivo.
