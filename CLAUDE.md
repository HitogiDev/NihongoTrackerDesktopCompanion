# CLAUDE.md

Guía para trabajar en este repositorio. El proyecto es el companion de escritorio
de **NihongoTracker** (repo hermano en `E:\Coding\NihongoTracker`).

## Comandos

```bash
npm run tauri dev      # app completa en desarrollo (Vite en :1420 + binario Rust)
npm run dev            # solo el frontend, sin acceso a comandos Tauri
npm run build          # tsc + vite build
npm run typecheck      # tsc --noEmit
npm run tauri build    # instalador (NSIS en Windows)
npm run test:rust      # cargo test (parser de releases y reproductores)
npm test               # vitest: lógica pura y stores del frontend
npm run check:i18n     # en y es con las mismas claves y {{placeholders}}
npm run bindings       # regenera src/lib/bindings desde los tipos de Rust
cd src-tauri && cargo check   # el ciclo rápido cuando tocas Rust
```

## Arquitectura

Toda la lógica de detección, red y persistencia vive en **Rust**. El frontend es
una vista: no habla con la API de NihongoTracker directamente.

```
src-tauri/src/
  lib.rs         Plugins, estado global, bandeja, registro de comandos
  state.rs       AppState (RwLock de tokio) + tipos de sesión compartidos
  config.rs      Settings serializables, con defaults
  db.rs          SQLite (rusqlite bundled): kv, vn_apps, outbox, pending_logs,
                 text_lines, text_state, watch_history
  platform/      Ventanas, foco, inactividad y reproductores por SO: windows_impl,
                 linux_impl (X11) + dbus (MPRIS, inactividad en Wayland), macos_impl
  players.rs     Reproductores conocidos + limpieza del título de ventana
  parser.rs      Parser de nombres de release (tests dentro)
  playback.rs    Posición real: IPC de mpv y interfaz web de MPC
  mpv_config.rs  Activa input-ipc-server en el mpv.conf del usuario (con su permiso)
  fushi.rs       Lee qué reproduce Fushi de su propia SQLite (solo lectura)
  watcher.rs     Bucle de detección; convierte sesiones en logs
  detect.rs      Obras sin registrar (motor de VN, emulador, Steam) a Pendientes
  engines.rs     Motores de VN: puntuación por exe, archivos y clase; limpieza del título
  emulators.rs   Emuladores: juego e ID desde el título, claves `<exe>#<id>`
  steam.rs       Juegos de Steam desde sus manifiestos (nombre, id para lanzar)
  launcher.rs    Cómo arranca Jugar: herramienta de idioma, Steam o directo
  locale_tools.rs Detecta Locale Emulator y NTLEA, descarga LE verificada
  program_guess.rs Rellena el alta manual desde un archivo o un proceso
  library_progress.rs Estado, tiempo y fechas de cada obra (lista de inmersión)
  line_echoes.rs Quita copias y partes repetidas de una línea
  title_parser.rs Sección y pista de ruta desde el título de una VN
  vn_routes.rs   Resuelve la pista `_route` a un `vnRoute` al enviar el log
  texthooker.rs  Cliente WebSocket Textractor/Agent + lector de portapapeles
  api.rs         Cliente REST (x-api-key)
  streak.rs      Aviso de "racha en riesgo": day-keys, ventana y antirruido
  local_stats.rs Copia local opcional de los logs y las estadísticas sin conexión
  discord.rs     Rich Presence opcional: política de privacidad + hilo de IPC
  presence_template.rs Plantillas de las líneas de Discord, con variables
  screenshots.rs Capturas de la ventana activa: atajo, miniaturas, galería
  i18n.rs        Los pocos textos que muestra Rust (bandeja y notificaciones)
  sync.rs        Outbox con reintentos + push de líneas
  jiten/         Integración opcional con Jiten: client, store (tablas), deck
                 (media → deck), mirror (logs a su lista), reader (parse y acciones)
  commands.rs    Superficie IPC
  manga/         Lector de manga: biblioteca local, CBZ, .mokuro, protocolo manga://,
                 sugerencias de vínculo con NihongoTracker (suggest.rs),
                 sesión de lectura, logs y minado con recorte (session.rs, crop.rs)
    webdav/      Fuentes WebDAV: client (HTTP y credenciales), propfind, layout,
                 sync (listado a la biblioteca), cache (LRU), ranged (CBZ por
                 rangos como Read+Seek), remote (de dónde sale cada archivo, descargas)
    ocr/         OCR integrado (ONNX vía `ort`): assets (archivos y SHA-256),
                 download, engine, beam, text, layout, worker (cola), export;
                 meiki (motor rápido meikiocr); owocr (cliente WebSocket del
                 owocr del usuario + conversión)
    suwayomi/    Extensiones vía Suwayomi-Server: assets (jar y JRE con SHA-256),
                 install, process (arranque headless), graphql (cliente),
                 catalog (lo que ve la UI, filtro adulto), library (series y
                 capítulos en la biblioteca)
packages/
  yomitan-content/  Renderer de structured content de Yomitan (TS), compartido
                    con el Frontend web. Sin Tauri dentro
src/
  i18n/          i18next: `locales/{en,es}/*.json`, un namespace por pantalla
  lib/ipc.ts     Único punto de entrada a los comandos Rust, tipado
  lib/bindings/  Tipos generados por ts-rs desde los structs de Rust (no editar)
  lib/types.ts   Reexporta bindings/ + lo que Rust pasa sin tipar (respuestas de la API)
  lib/logRules.ts Campos obligatorios por tipo de log, compartidos por todos los formularios
  store/         zustand: settings, tracker, hooker (se alimentan de eventos)
  screens/       Dashboard, Stats, Queue, Library, Manga, Texthooker, Settings, Onboarding
  components/ui/ Design system copiado de NihongoTracker/Frontend
```

### Flujo de datos

1. `watcher.rs` sondea cada `poll_interval_ms` y publica un `TrackerSnapshot`
   por el evento `tracker://state`.
2. El frontend nunca hace polling: escucha eventos y llama comandos.
3. Los logs terminados van al **outbox** de SQLite, nunca directos a la red.
   `sync.rs` los drena cada 30 s y al confirmar desde la UI. Cada drenaje va
   bajo `AppState::outbox_flush`: sin él, dos drenajes simultáneos leen las
   mismas filas y el log sale dos veces. Además cada envío lleva el id de la
   fila como `Idempotency-Key`, así que reintentar tras una respuesta perdida
   tampoco duplica. Editar una fila (`update_outbox`) toma el mismo lock: un
   drenaje en curso tiene el payload viejo en memoria.
4. El cronómetro de una sesión suma el tiempo real entre ticks (`Instant`), no
   el intervalo configurado: el resto por debajo del segundo se arrastra en
   `elapsed_carry_ms`.

### Quién manda en cada cosa

- La sesión del texthooker (`content_id`) la fija **Rust** al detectar una VN, no
  el frontend: la ventana puede estar en la bandeja y su listener no dispararse.
- El cronómetro de una VN detectada lo lleva el watcher; el temporizador manual
  de la pantalla del texthooker solo se usa cuando no hay sesión automática.
- El XP nunca se calcula en el cliente: se pide a `POST /api/logs/preview-xp`.
- El día del usuario lo decide `streak.rs`, no el frontend ni el reloj del SO.

### Ventanas

Cada webview es un proceso de renderizado, así que solo existen cuando hacen falta:

- `main` se construye oculta (`build_main_window`) y **se muestra desde el
  frontend** tras el primer render, para que no haya fogonazo en blanco. Rust
  la muestra igualmente a los 4 s si la página no carga. Con `start_minimized`
  no se construye hasta que la bandeja o otra instancia la piden
  (`show_main_window`).
- Por eso un evento dirigido a `main` puede no tener a nadie escuchando. Lo que
  la abre con un encargo (log de racha, navegación desde el overlay) pasa por
  `open_main_with`: evento si ya existe, `main_intent` si hubo que crearla, y la
  página lo recoge con `take_main_intent`. Lo que deba pasar aunque `main` no
  exista (abrir el texthooker al detectar una VN) lo hace Rust.
- El overlay de sesión existe solo mientras `overlay_enabled`; apagarlo lo
  destruye. El overlay de lectura y su popup se crean la primera vez que se
  quieren para una VN y viven hasta el cierre: las ventanas de ajustes son
  hijas del popup y morirían con él.
- Ajustes (`settings`), los ajustes del overlay de lectura y el lector de
  manga **se cierran de verdad** al pulsar la X: oculta, una webview conserva
  su renderer (entre 70 y 90 MB medidos) y no guardan nada que merezca
  conservarlas. `settings_closed` va en `WindowEvent::Destroyed`, que también
  llega cuando muere con el popup. Un campo numérico con un guardado
  pendiente lo hace al desmontarse (`NumberSetting`). Solo el texthooker se
  oculta (guarda líneas y cronómetro), y `main` se oculta en la bandeja.
  **Solo los ajustes del overlay de lectura** van siempre encima, para verse
  sobre su diccionario; Ajustes es una ventana normal.
- El estado del overlay de lectura (`reading_overlay::Runtime`, en `AppState`)
  existe aunque sus ventanas no: la última línea y el hook nativo de la obra
  (`OverlayState::hook`, por `content_id`, venga de donde venga la selección)
  los fija Rust (`sync_hook` en cada tick y al elegir hook). El overlay no lee
  `tracker.game_hook`, así que si se crea con la VN ya hookeada desde el
  texthooker, arranca enganchado.
- El overlay de lectura es `focusable(false)`, así que sus teclas van al juego
  y una VN salta texto con Ctrl. El **escudo de Ctrl**
  (`platform::shield_ctrl`, `reading_overlay::ctrl_shield_blocks`) se traga
  las pulsaciones de Ctrl mientras el cursor está sobre el overlay o su popup,
  el juego tiene el foco y no está en click-through
  (`reading_overlay.block_ctrl_on_hover`). En Windows es un `WH_KEYBOARD_LL`
  en su propio hilo, instalado solo mientras el overlay está visible. Cada
  pulsación y su suelta van por el mismo camino (`platform::ctrl_event`): si
  no, el juego vería un Ctrl pulsado que nunca se suelta y saltaría sin fin. Si
  se pulsa otra tecla con un Ctrl tragado, es un atajo (Ctrl+Shift+I): se
  reinyectan el Ctrl y la tecla con `SendInput` y ese Ctrl deja de tragarse.
  En Linux y macOS es un no-op (`Capabilities::ctrl_shield`).
- **Botones del ratón** (`Settings::mouse_bindings`, Ajustes → Novelas):
  central, atrás y adelante pueden hacer una captura, minar la última línea,
  mostrar el overlay o alternar su clic a través. `platform::watch_mouse_buttons`
  lo arma el tick con la máscara de botones asignados y el pid de la VN; en
  Windows es un `WH_MOUSE_LL` en su hilo (como el escudo de Ctrl), instalado
  solo con algún botón asignado y una VN en marcha. Un botón asignado se traga
  (pulsación y suelta) solo si el juego tiene el foco; el hook solo manda el
  botón a un canal y `mouse_bindings.rs` ejecuta la acción. Linux y macOS:
  no-op (`Capabilities::mouse_buttons`).
- **Quick Shot** (`quick_shot.rs`, ventana `quick-shot`): lee con OCR una caja
  de la ventana del juego, para lo que el hook no lee. Se abre con
  `quick_shot_shortcut` (registrado con `screenshots::register_shortcut`) o un
  botón del ratón. `platform::capture_game_window(pid)` captura la VN en curso
  (o la ventana con foco) sin pasar por disco y dice dónde está; la ventana,
  sin bordes y encima de todo, se pone sobre el juego con la **captura
  congelada** (`quick_shot_image`, JPEG), así la caja va en píxeles de la
  captura y no hay que casar coordenadas de pantalla. Rust recorta y lee con
  el motor de los ajustes (`Service::recognize_image`, `Work::Image`, prioridad
  de caja dibujada; owocr también), manda el texto a `texthooker::ingest` como
  `IngestSource::Ocr` (filtros de siempre, sin máquina de escribir ni límite
  de longitud) y cierra la ventana de verdad. Esc o clic derecho la cierran.
- **Overlay alineado** (`reading_overlay.placement = aligned`, `appearance`
  transparent | visible; solo donde hay capturas, no en Wayland). La ventana
  del overlay cubre la del juego y el texto hookeado se pinta encima del suyo.
  `spawn_aligner` (cada 400 ms, fuera del tick) sigue la ventana
  (`platform::game_window_bounds`, la misma que `capture_game_window`) y,
  con cada línea nueva, al moverse o cada 5 s, captura, pide las líneas al OCR
  (`Service::recognize_lines`, `Work::Lines`: **meikiocr si está instalado**,
  que da la caja de cada carácter (`meiki::Engine::recognize_screen`, `kept`);
  si no, el motor elegido, con los caracteres repartidos por igual en cada
  línea, `ScreenLine::even`) y `overlay_align::place` (puro, con tests; idea de
  kimochi) busca la línea: LCS sin puntuación ni espacios, líneas con ≥ 60 %
  de sus caracteres en la línea hookeada y ≥ 60 % de ella cubierta, en orden de
  lectura; cada fila recibe paso y comienzo por medianas (`fit`).
  `OverlayState.placement` (filas en píxeles de la captura = físicos de la
  ventana, con su `offset` UTF-16 en la línea) viaja en el estado; sin
  coincidencia la línea sale en una caja abajo. La página mide lo que se puede
  señalar (`data-hit`) y lo manda (`reading_overlay_hit_areas`): fuera de eso
  la ventana deja pasar el ratón al juego. Transparente: texto `transparent`
  sobre un fondo con alfa mínimo (con alfa 0 algunos sistemas dejan pasar el
  ratón). `alignedRowStyle` (puro, con tests) convierte el paso en
  `font-size` + `letter-spacing`. Alineado no hay barra ni geometría guardada.
- **Elegir el hilo del hook mirando la pantalla** (`hook_pick.rs`, puro y
  con tests; idea de kimochi). Mientras el juego no tiene hook elegido,
  `native_hook` recuerda la última línea de cada hilo (`Picker`, por
  `generation`). Cuando dos o más hablaron en los últimos 3 s, como mucho cada
  2 s, captura el juego, lo lee con `recognize_lines` (el mismo OCR que el
  overlay alineado; sin OCR utilizable no hace nada) y `choose` se queda con el
  hilo cuyo texto está en pantalla: LCS con ≥ 4 caracteres y ≥ 60 % del texto,
  un hook de API del sistema (`is_generic_api_hook`: gdi32, DrawText…) y un
  hilo con más de 4 líneas en 3 s puntúan menos. El elegido se guarda como una
  elección manual (`select_hook` + `set_native_hook_code`) y su línea entra
  en el texthooker; una elección del usuario siempre manda, porque solo se
  busca sin ninguna. La clave del hilo ya era estable entre arranques (código
  + `ctx2`; la dirección `ctx` solo en TYPEMOON).
  "Olvidar hook" (`forget_native_hook`) borra la elección y vuelve a
  buscar. Sin OCR utilizable, el panel de LunaHook ofrece descargar meikiocr
  (`MeikiDownload`, `manga_ocr_install` con `engine: meiki`).
- **Hook nativo** (`native_hook.rs` + el helper `native/game-hook/main.cpp`,
  LunaHook en un proceso aparte). En Windows el helper recibe `--pid`. En
  **Linux** el juego es de Windows bajo Wine o Proton y el helper (el mismo
  `.exe`, compilado con MinGW por `scripts/build-native-game-hook.mjs`; paquete
  `mingw-w64` en CI y release, recursos en `tauri.linux.conf.json`) corre
  **dentro de su prefix**: `Launch::plan` lee `/proc` (`platform::process_info`)
  y `wine::target` (puro, con tests; adaptado de kimochi) decide el `wine` del
  propio juego (junto a su loader: `lib/wine/<arch>-unix` → `bin/wine`, o
  `files/bin/wine` de Proton), su entorno (`WINE*`, `PROTON_*`,
  `STEAM_COMPAT_*`, el `LD_LIBRARY_PATH` sin rutas del contenedor; sin el de una
  AppImage) y el `.exe` en disco por `dosdevices`, del que sale la arquitectura.
  Los pids de Wine no son los de Linux: el helper recibe `--image <nombre en
  base64>` y busca el proceso con Toolhelp (hasta 5 s). Fuera en esta versión,
  con un código que la UI traduce (`HELPER_ERRORS` en `NativeHookChoices`):
  Flatpak (`wine-flatpak`) y un contenedor cuyo Wine o prefix no existen fuera
  (`wine-container`). Lo demás (registros, elección de hilo, texthooker) es lo
  mismo en los dos sistemas. Sin probar todavía con Proton bajo el runtime de
  Steam.
- **Pausar el juego al buscar** (`reading_overlay.pause_game_on_lookup`,
  apagado por defecto, experimental; `game_pause.rs`, idea de kimochi).
  Mientras el overlay está visible con el popup en modo `dictionary`, el
  bucle de 150 ms (`game_to_pause` → `game_pause::reconcile`) pide pausar el
  pid de la VN. **La app nunca suspende nada**: lo hace un guardián, el mismo
  ejecutable con `--game-pause-guard <diario>` (`main.rs`), que habla por
  stdin (`suspend <pid>`, `resume`, `beat`, `quit`) y reanuda: al pedírselo,
  sin latido 3 s (la app manda uno por segundo), al cerrarse su stdin (la app
  salió o murió), a los 10 min pase lo que pase y si entra en pánico. Antes de
  suspender escribe `<pid> <inicio>` en `app_data_dir/game-pause.journal`; un
  guardián nuevo reanuda lo que diga (al arrancar la app, `recover`, y cuando
  la app ve que el suyo murió). Un pid se identifica con su hora de inicio
  (`platform::process_identity`), así que uno reutilizado no se toca; nunca
  0, 1, el guardián ni su padre (`may_suspend`). `platform::suspend_process`:
  `NtSuspendProcess` en Windows (un proceso protegido o elevado niega el
  handle), `SIGSTOP`/`SIGCONT` en Linux y macOS. Solo el proceso del juego,
  no sus hijos ni el wineserver. La lógica del guardián es pura (`Guard`) y
  tiene tests; probado en Windows contra un proceso real (suspender, latidos,
  stdin cerrado, guardián matado y recuperado por el diario).
- `window_chrome.rs`: barra de título con el tema de daisyUI y Mica tras la
  sidebar en Windows 11 (`data-vibrancy` en `<html>`; sin él no cambia nada).
- Cada pantalla es un chunk (`React.lazy` en `App.tsx`): todas las ventanas
  cargan el mismo bundle.
- `src/lib/desktop.ts` anula **siempre** el menú contextual del webview,
  también en campos de texto (en desarrollo trae "Inspeccionar"; Mayús+clic
  derecho lo deja salir solo en desarrollo), y en producción sus atajos. El
  clic derecho es el menú de la app: `useContextMenu` en lo que tiene uno
  (`components/ContextMenu.tsx`: flechas, Esc, tecla de menú o Mayús+F10) y
  `TextMenu` (montado una vez en `main.tsx`, para todas las ventanas) en
  campos, `contenteditable` y `.selectable`: Cortar, Copiar, Pegar y
  Seleccionar todo, con `execCommand` para que el campo reciba su `input` y
  Ctrl+Z lo deshaga. Pegar lee el portapapeles por Rust (`clipboard_text`,
  arboard): el webview pediría permiso. Los atajos de la app
  (Ctrl/⌘+1…8, `,`, `L`, `T`) viven en `Sidebar`.

### Actualizaciones

`updater.rs` sobre `tauri-plugin-updater`, contra
`releases/latest/download/latest.json` del repo de GitHub. Lo publica
`.github/workflows/release.yml` al empujar un tag `v*` (la versión sale de
`tauri.conf.json`).

- Busca a los 30 s del arranque y cada 6 h si `auto_update_check`; avisa una vez
  por versión (`kv:updater:notified_version`). **Instalar siempre lo decide el
  usuario**, desde Ajustes → App o el aviso de la sidebar.
- La clave pública está en `plugins.updater.pubkey`; la privada no está en el
  repo: va en el secreto `TAURI_SIGNING_PRIVATE_KEY`. Si se pierde, las copias
  instaladas no aceptarán ninguna release nueva.
- En macOS el actualizador necesita el `.app.tar.gz`, que solo sale con `"app"`
  en `bundle.targets`: sin él `latest.json` no tiene entradas `darwin-*` y
  los Mac nunca se actualizan. El `.dmg` es solo para la primera instalación.
- Las notas salen de los títulos de los PRs (`generate-notes`, sin los
  `chore: release`). En `latest.json`, que la app enseña como texto plano, van
  solo los títulos; la página de la release añade la tabla de descargas
  (job `downloads`). Así que el título del PR es lo que lee el usuario.
- Los archivos se llaman `NihongoTrackerDesktopCompanion_<versión>_…`
  (`assetNamePattern`): con el `productName` GitHub cambia el espacio por un punto.
- La AppImage que sube tauri-action lleva el `libwayland` de Ubuntu, que choca
  con una Mesa más nueva (Arch: `EGL_BAD_PARAMETER` y ventana en blanco). El
  job `appimage` lo quita (`scripts/appimage-unbundle-wayland.sh`), la vuelve a
  firmar y corrige la firma en `latest.json`, después de todos los builds para
  no pisarse con ellos. `WEBKIT_DISABLE_DMABUF_RENDERER` solo no basta.
- Solo la AppImage se reemplaza sola en Linux; con .deb/.rpm la UI enlaza a la
  release (`UpdateInfo::can_install`).
- `tauri-plugin-updater` está fijado a `~2.12`: desde 2.13 exige Tauri 2.12.
- El repo tiene que ser público: la app descarga las releases sin autenticarse.

### Estadísticas

El heatmap de Actividad (`components/stats/ActivityOverview.tsx`) y la pantalla
Estadísticas (`screens/Stats.tsx`) salen del mismo endpoint que la web,
`GET /api/users/:username/stats` (comando `user_stats`). No se manda zona
horaria ni hora de inicio del día: el servidor usa las de la cuenta y cada log
llega ya en su día (`localDate`). El cliente solo calcula el "hoy" de la cuenta
(`todayKey`). Excluye los logs privados, igual que la web.

- La respuesta con `timeRange=total` trae la fecha de cada log, así que el
  heatmap no pide los logs aparte. Se cachea 5 min (`useUserStats`) y `App` la
  marca vieja con `outbox://changed`.
- Lo que se deriva en el cliente es puro y con tests (`lib/stats.ts`). Las
  cifras que la web también calcula en el cliente (velocidad media, días con
  inmersión, velocidad por periodo como media de cada log) siguen su fórmula.
- Las tarjetas del Resumen calcan las de `StatsScreen.tsx` de la web
  (`components/stats/StatCards.tsx`): mismos grupos, iconos, colores, unidades,
  textos y condiciones para mostrarse; los gráficos llevan sus iconos. Si
  cambias una, compárala con la web.
- La pestaña Gráficos es la de la web: Chart.js (`chart.js`, `react-chartjs-2`,
  `chartjs-plugin-zoom`, las versiones de la web), con sus componentes en
  `components/stats/charts/` y los mismos grupos, tamaños y controles. Los datos
  los prepara `lib/statCharts.ts` **calcando la web, rarezas incluidas** (en la
  velocidad, un hueco repite el último valor y la semana empieza en lunes; las
  horas del progreso solo suman logs con `time`): no lo "arregles" solo aquí.
  Solo esa carpeta importa Chart.js, así que queda en el chunk de la pantalla.
- El heatmap es HTML propio.
- **Sin conexión** (`local_stats.rs`, `offline_stats`, activado por defecto y
  desactivable porque ocupa disco; Ajustes → App y el paso Seguimiento del
  onboarding):
  copia compacta de los logs en `app_data_dir/stats-copy.json`, **fuera de la
  SQLite** para que apagarlo libere el espacio y no viaje en las copias de
  seguridad. Se borra al apagarlo o al cambiar de servidor o clave. La lista
  `users/:u/logs?limit=0` trae también los privados sin marcarlos: solo se
  guardan los que las estadísticas del servidor contaron (mismo tipo, instante
  y XP). La dificultad jiten sale de esa respuesta, y la inmersión manual de la
  cuenta es lo que sus totales tienen de más. `compute` calca
  `getUserStats` del backend (periodos, minutos, sin registrar, qué sigue el
  filtro de tipos): si cambia allí, cámbialo aquí. Se actualiza al volver la
  conexión, tras entregar logs y cada 6 h. `user_stats` prefiere siempre el
  servidor; usa la copia sin conexión o ante un error no permanente (nunca un
  401) y lo dice en `local`. Suma los logs del outbox sin enviar, con XP 0:
  el XP no se calcula en el cliente. Evento `stats://local-copy`.

### Recordatorio de racha

`streak.rs` avisa antes de que acabe **el día de la cuenta**: en su zona horaria
(`user.settings.timezone`, por defecto `UTC`), no en la del sistema operativo, y
empezando a su hora (`user.settings.dayStartHour`). La day-key `YYYY-MM-DD`
tiene que salir idéntica a la del backend (`Backend/src/services/streaks.ts`), y
hay tests con valores calcados de su `getUserDayKey`, cambios de hora incluidos,
para que no se desvíe.

- `dayStartHour` se lee como `resolveDayStartHour` (no entero = 0, recortado a
  0–12) y viaja en `StreakStatus.day_start_hour`. Como `shiftByDayStart`, **resta
  horas transcurridas** al instante antes de sacar la fecha, no horas de reloj:
  la noche de un cambio de hora el día puede empezar una hora de reloj antes o
  después. No lo "arregles" solo aquí.
- Lo usan `today_key`, `at_risk`, `minutes_left` y la ventana de riesgo
  (`minutes_to_day_end`: hasta el fin del día del usuario, no hasta medianoche),
  el antirruido y el bloque «Hoy» del Dashboard (`summarize_today`). Sin
  respuesta del servidor todavía, UTC y medianoche.
- La hora fija es **de reloj** (`dayStartHour` no la mueve: 21:00 son las 21:00),
  pero su margen de 10 min acaba con el día del usuario: no pasa al siguiente.
- `lastStreakDate` es un **ancla de medianoche UTC** de una day-key ya
  desplazada, así que se lee en UTC (`getDayKeyFromUTCDate`) y sin desplazarla
  otra vez. Convertirla a la zona del usuario correría el día para todo el que
  esté al oeste de Greenwich.
- Está en riesgo si `currentStreak > 0` y la day-key del ancla no es la de hoy.
- Los logs con `unknownDate: true` no cuentan para la racha: "he enviado un log
  hoy" no prueba nada, sólo lo hace `lastStreakDate`.
- Antirruido: una notificación por day-key como mucho (persistida en
  `kv:streak:notified_day`), y **siempre se reconsulta** justo antes de
  dispararla, porque el log pudo entrar desde la web o el móvil.
- Presupuesto de red: `streak::budget` decide la antigüedad admisible —5 min
  dentro de la ventana, 1 h fuera— y **todo** el mundo pide por `streak::refresh`,
  incluida la UI, así que abrir el dashboard no gasta peticiones extra. La
  comprobación de conexión (el botón Sincronizar) usa la misma respuesta de
  `auth/verify` y la guarda como racha (`streak::store`), y entregar un log la
  marca vieja (`streak::mark_stale`): la siguiente consulta pregunta aunque el
  presupuesto diga que no. Sincronizar invalida además las consultas que salen
  del servidor (estadísticas, racha, hoy, últimos logs): un log hecho en la web
  no pasa por el outbox y nada más avisaría.
- Un 401 apaga el bucle (`streak_auth_failed`) y emite `streak://auth-required`;
  sólo `save_settings` lo rearma. Nada de reintentar una clave revocada.
- La notificación es accionable en Windows y Linux: el plugin de Tauri no expone
  el clic en escritorio. En Windows el toast se construye con
  `tauri-winrt-notification` (botón + `on_activated`), con el AppUserModelID de
  la app y `POWERSHELL_APP_ID` de reserva; en Linux con `notify-rust` y
  `wait_for_action` en un hilo. En macOS cae al plugin, sin botón. El clic (y la
  entrada de la bandeja) emiten `streak://open-log`.

### Jiten

Integración opcional con jiten.moe (`src-tauri/src/jiten/`): los logs se
reflejan en la cuenta de Jiten y el texthooker, el overlay de lectura y el
lector de manga funcionan como JitenReader. Ya no hay extensiones de webview
(Yomitan/JitenReader se quitaron en `32b4824`): el diccionario local es
`dictionary.rs` y lo de Jiten es esto.

- **Todo detrás de un interruptor** (`jiten_enabled`, apagado por defecto).
  Apagado, no existe: ni colores, ni tarjeta, ni botones, ni peticiones; Ajustes
  → Jiten enseña solo el interruptor. La puerta es una: `jiten::active` en Rust
  (ajuste + key + no rechazada) y `useJitenReader()` en el frontend. Una
  superficie nueva consulta esa puerta, nunca el ajuste suelto.
- **La key no sale de Rust**: `kv:jiten:api_key`, no está en `Settings`. La UI
  solo ve `JitenStatus`. Se comprueba antes de guardarla
  (`user/vocabulary/known-ids/amount`, un endpoint por usuario: con una key mala
  es 401, no una respuesta anónima). Un 401/403 en cualquier llamada
  (`jiten::note_error`) lo apaga todo hasta que se escribe otra.
- Auth `X-Api-Key` (Jiten acepta también `Authorization: ApiKey …`). Base
  `jiten_api_base_url`, por defecto `https://api.jiten.moe/api`. 300 peticiones
  por minuto y usuario; `reader/parse` admite como mucho 81.000 caracteres.
- **Jiten no tiene logs por sesión** (verificado en sus controladores). Lo que
  tiene es una lista por deck: una entrada en curso con `charactersRead` total,
  el estado del deck y las unidades completadas. Así que un log entregado a
  NihongoTracker (gancho tras `mark_sent` en `sync::flush`) va a
  `jiten_outbox` y `jiten::mirror` hace: sumar sus `chars` a la entrada en curso
  (o abrir una), poner el deck en Ongoing si estaba en None/Planning/Paused (nunca
  baja un Completed) y subir el episodio si se conoce (`_jiten.unit`, que
  `confirm_pending` saca de `_detected` y `api::create_log` quita). Un título
  Completed/Dropped sin entrada en curso no abre otra pasada. La decisión es pura
  (`progress`, `follow_up`) y tiene tests.
- El PUT de `charactersRead` **reemplaza**, no suma: antes de enviarlo se guarda
  el objetivo en `jiten_outbox.target_chars` y un reintento que ve la entrada ya
  en ese valor no vuelve a sumar. Cola y bucle propios (y su lock): Jiten caído no
  frena el outbox de NihongoTracker ni aparece en la Cola.
- El deck de una media sale de `GET /api/media/:type/:id` de NihongoTracker
  (`jitenDeckId` manual o `jiten.mainDeck.deckId`, lo que ya calcula el backend)
  y, si no, de `media-deck/by-link-id` con la misma tabla que el backend (VNDB 2
  con `v17`, AniList 4, Google Books 6). Caché en `jiten_decks`: 30 días un
  acierto, 1 día un fallo.
- **Lector**: `jiten_parse` con caché por línea en `jiten_parse_cache` (SHA-256
  del texto, `parseVersion`, poda a 20.000 filas). Del caché solo caducan los
  estados (`knownState`), que se refrescan con `reader/lookup-vocabulary` si
  tienen más de 5 min (`Runtime::states`). Los offsets de los tokens son UTF-16,
  como las cadenas de JS. En el frontend, `useJitenStore` guarda tokens y
  palabras fuera del estado de React (un `version` avisa) y `JitenText` pinta
  cada palabra como `.jiten-word` con una clase `jw-<estado>` por cada cosa que es.
  `textHitAtPoint` recorre todos los nodos de texto, así que el hover sigue
  midiendo en la línea entera; con el lector activo la búsqueda arranca en el
  inicio de la palabra de Jiten (`useDictionaryHover`, `ReadingOverlay`).
- `DictionaryPopup` pinta `JitenCard` encima de los diccionarios locales solo
  para la línea con la que se abrió (no al seguir un enlace de una definición) y
  pide él mismo el parse, así que sirve igual en el popup del overlay. Acciones:
  calificar (`srs/review`), no olvidar / lista negra (`srs/set-vocabulary-state`
  con `neverForget-add`/`-remove`, `blacklist-add`/`-remove`: el nombre a secas es
  un 400; el botón quita el estado si la palabra ya lo tiene, Mastered = no olvidar),
  añadir al mazo elegido en Ajustes (`srs/study-decks/{id}/words`, solo listas de
  palabras, `deckType` 2, con la frase y el título de la obra como fuente) y el
  "+" de Anki. El estado nuevo viaja por `jiten://word-state` a todas las
  ventanas. En manga cada bloque se parsea entero y `splitByLines` reparte las
  palabras por línea.
- **Estilo de las palabras** (`lib/wordStyle.ts`, puro y con tests), el de
  JitenReader (`src/shared/word-style`, MIT; sus temas copiados tal cual, más
  uno por acento): una lista de efectos por estado (los de Jiten, `frequent`
  —desconocida con rango ≤ `frequentRank`—, `i-plus-one` —la única desconocida
  de una línea de 3+ palabras— y heiban/atamadaka/nakadaka/odaka). Se guarda
  como JSON en `Settings.jiten_word_style` (vacío = el predeterminado) y
  `JitenWordStyle` (en `main.tsx`) lo convierte en un `<style>` por ventana,
  solo con el lector y el coloreado activos. Las reglas excluyen el texto
  oculto sobre una página de manga. El editor (`JitenWordStyleEditor`) guarda
  400 ms después del último cambio.

### Salas del texthooker

Las salas compartidas van por Socket.IO **desde el webview** (`src/lib/room.ts`),
no desde Rust, porque el protocolo es el mismo que el de la web y así una sala
sirve para los dos clientes. El handshake del socket autentica con la cookie
`jwt`, que aquí no existe, pero el servidor la trata como opcional y
`join_room` acepta el `username` en el propio evento. El `hostToken` se guarda
en `localStorage` con la misma clave que la web (`hostToken_<roomId>`), así que
retomar una sala funciona indistintamente desde el escritorio o el navegador.
Ojo con el formato: por socket las líneas viajan con `japaneseCount`.

### Discord Rich Presence

Opt-in y apagado por defecto: con el toggle apagado no se lanza el hilo ni se
abre ningún socket. Lo que se publica lo decide `discord::decide`, una **función
pura**, y la pantalla de ajustes llama exactamente a esa misma función para el
preview: lo que ve el usuario ahí es literalmente lo que verán los demás, no una
maqueta.

Orden de la política, y no se puede reordenar:

1. Obra o proceso en la lista negra con `mode: block` → no se publica **nada**, ni genérico. Con `mode: generic` (privacidad por obra) cuenta como el modo genérico del punto 2.
2. `isAdult`, media sin resolver, o el modo genérico global → presencia genérica
   ("Inmersión en japonés"), sin título ni portada. El progreso (episodio o
   caracteres) sí se queda: no identifica nada.
3. Si no, la presencia completa. Solo aquí aplica el constructor de presencia
   (`Settings::discord_template`, `presence_template.rs`, adaptado de shiori):
   plantillas de las tres líneas con variables (`presence_template::VARIABLES`).
   Una variable vacía quita su segmento y el separador. Una línea vacía conserva
   el texto por defecto. `discord_template_preview` rellena la plantilla con la
   sesión actual o con valores de ejemplo.

- `isAdult` viaja con los datos, no se consulta al vuelo: `MediaMatch.is_adult`
  y la columna `vn_apps.is_adult` (migración en `db::MIGRATIONS`, porque SQLite
  no tiene `ADD COLUMN IF NOT EXISTS`). Si añades otra ruta que cree un
  `MediaMatch` o un `VnApp`, arrastra el flag o el título acabará en Discord.
- Una VN en pausa (`counting == false`) limpia la presencia **salvo** que
  `discord_show_idle` esté activo (por defecto sí): entonces la mantiene con el
  texto "idling" ("Inactivo en <título>") y la portada, pero la lista negra le
  sigue aplicando igual. El reproductor de vídeo en pausa siempre limpia.
  También se limpia al cerrar la app (`RunEvent::Exit`) y al apagar el toggle.
- El IPC del crate es **bloqueante**, así que vive en su propio hilo de SO con un
  `std::sync::mpsc`. Nunca en un worker de tokio, y un fallo de IPC no puede
  llegar al watcher.
- Límite de Discord: ~1 update cada 15 s. El hilo guarda un único `pending` que
  se **sobrescribe**, así que los estados intermedios se descartan, no se
  encolan. Los `clear` se saltan el límite: una presencia colgada es una fuga.
- Reconexión con backoff 2 s → 60 s. Que Discord no esté abierto no es un error,
  y no bloquea el arranque.
- `timestamps.start` es el inicio de la sesión: cuenta Discord, no nosotros.
- El Application ID lo pone el usuario en ajustes (hay que crear la app en el
  Developer Portal y subir los assets); sin él no se intenta conectar.

### Renderer de diccionario

`packages/yomitan-content` es un paquete TypeScript **sin nada de Tauri**: lo
consume este webview (`file:packages/yomitan-content`) y también el Frontend web
(por ruta relativa entre repos hermanos). Rust devuelve el JSON del glosario tal
cual; todo lo que es presentación vive ahí, para que los dos clientes enseñen una
definición igual.

Lo que hay que saber antes de tocarlo:

- El alcance está cerrado por el censo de las 435.448 entradas de Jitendex: 8
  tags, los once hooks por encima del 10 %, tres `data-sc-class`. `table` e `img`
  quedan fuera **de momento** — no se descartan, se renderiza su contenido y se
  cuenta en `RenderDiagnostics`.
- **Nunca `innerHTML` ni `dangerouslySetInnerHTML`**, y **nunca se emite un
  `href`**: un `<a>` interno (`?query=…`) se convierte en `<button>` que pide otro
  lookup, y cualquier otro se queda en texto. Por eso no hay lista negra de
  esquemas: `javascript:` simplemente no es la forma interna.
- El `styles.css` del diccionario se pasa por `scopeDictionaryCss` y va en un
  `<style>` dentro del popup. Nunca global: sale de un zip que importó el usuario.
- Los mapas de clases se reparten así: `data-sc-class` pone la forma (badge,
  caja) y `data-sc-content` solo color y tipografía, porque en los datos
  `part-of-speech-info` siempre viene con `tag` y `xref` siempre con `extra-box`.
  Si los dos ponen badge, sale `badge-sm badge-xs` con dos colores peleándose.
- El paquete no tiene ni una cadena visible: el botón de volver y sus textos los
  pone cada app con su i18n. `useLookupHistory` solo lleva la pila.

### Lector de manga

Biblioteca local y lector en `src-tauri/src/manga/` y `src/screens/Manga.tsx` +
`src/screens/manga/`. El plan completo (WebDAV, OCR, Suwayomi) está en
`docs/plan-lector-manga.md`; están hechas todas las fases, de M0 a M7.

- **El webview no lee el disco.** Páginas, miniaturas y portadas van por el
  protocolo `manga://` (`protocol.rs`, registrado en `lib.rs`):
  `page/<volumen>/<n>`, `thumb/<volumen>/<n>`, `strip/<volumen>/<n>` (la
  tira de páginas del lector), `cover/<serie>`. Solo ids
  opacos; el archivo sale de la base de datos, nunca de la URL. `parse` solo
  decodifica `%2F` (lo que hace `convertFileSrc`) y rechaza cualquier otro
  carácter: no añadas formas que acepten rutas. Las páginas de una carpeta se
  vuelven a comprobar dentro de la carpeta tras resolver enlaces. La URL la
  construye `src/lib/manga.ts` (`mangaUrl`), que deja a `convertFileSrc` el
  esquema de cada SO (`http://manga.localhost` en Windows).
- **CBZ desconfiado** (`archive.rs`): nombres con `..`, absolutos o con `:`
  no son páginas; una entrada que infla más de 50:1 (por encima de 2 MB) es
  una bomba; toda lectura corta a 64 MB diga lo que diga la cabecera. Orden
  natural (`natural_cmp`, carpeta a carpeta) sin `__MACOSX` ni ocultos. Un
  CBZ en disco (local, o remoto bajado entero) se queda abierto con su
  directorio leído entre página y página (`read_page_at`, los últimos 4, por
  ruta + tamaño + fecha: uno que cambia se reabre); borrar una copia sin
  conexión los suelta antes (`close_under`).
- **Detección** (`library.rs`): carpeta con imágenes = tomo, `.cbz`/`.zip` =
  tomo, `<Vol>.mokuro` junto a `<Vol>.cbz` o a `<Vol>/` = texto, la carpeta que
  lo contiene = serie. `<Vol>.webp` y `cover.*` son portadas, no páginas. Los
  ids son UUID v5 de la ruta (`stable_id`): el progreso (`manga_progress`, sin
  clave foránea a propósito) sobrevive a un reescaneo y a un disco que vuelve.
  Una raíz que no existe se salta, nunca se vacía. Raíces solapadas se
  rechazan. Un archivo sin cambios (tamaño + fecha) no se reabre.
- El escaneo va en `spawn_blocking`, de uno en uno (`manga::Runtime::scanning`),
  y al abrir la pantalla como mucho uno por minuto; emite
  `manga://library-changed`. Las miniaturas viven en
  `app_cache_dir/manga/thumbs/<volumen>/` y se borran cuando cambia la firma
  del tomo. Una portada propia (`cover.*` o la remota) va en
  `cover-<serie>-<versión>/`: cachear una versión nueva borra las viejas
  (`thumbs::drop_other_covers`) y el reescaneo, la sincronización WebDAV y
  quitar una fuente barren las de series que ya no están
  (`sweep_library_covers`). Las portadas miden `COVER_WIDTH` = 320 px (se
  pintan a 136–200 px; a 480 cada una decodificada ocupaba más del doble y la
  rejilla monta 120). Cambiar el ancho deja archivos `<n>-<ancho>.jpg` viejos:
  añade el anterior a `OLD_COVER_WIDTHS` y `sweep_library_covers` los borra
  una vez (`kv:manga:covers:width`).
- `.mokuro` (`mokuro.rs`) se lee con serde tolerante: campos de más se ignoran,
  de menos toman su valor por defecto. Las páginas se casan por final de ruta,
  luego por nombre sin extensión y, si no casa nada pero el número coincide,
  por orden. `manga_page_text` (la caché del OCR futuro) guarda páginas en ese
  mismo formato y solo rellena las que el `.mokuro` no cubre.
- `manga_sources.auth_json` no sale de Rust: ningún struct de la UI lo lleva
  (igual que la clave de API, en claro en la SQLite y dentro de las copias).
- **Ventana `manga-reader`**: una sola, en `open_aux_window_inner`,
  `capabilities/default.json` y `App.tsx`. Rust guarda a qué tomo apunta
  (`Runtime::reader`); la página lo pide con `manga_reader_target` al cargar o
  lo recibe por `manga://reader-open` si ya existe. Se cierra de verdad (no se
  oculta con "minimizar a la bandeja") y guarda la página en
  `onCloseRequested`; mientras se lee, con debounce de 600 ms.
- Disposición (una, doble, tira), dirección y "portada sola" son por serie;
  ajuste, fondo y capa de texto, globales (`manga::reader::prefs`, en `kv`).
  Las dobles páginas (`buildSpreads`) dejan sola una página ancha (proporción
  > 1,15) y reanudan los pares tras ella. Los tamaños de página salen de
  `fitSpread`, en píxeles exactos, para que la capa de texto case con la imagen.
- La lógica pura del lector está en `reader/layout.ts` y `reader/textLayer.ts`
  con sus tests: navegación por teclado según la dirección (en RTL la flecha
  izquierda avanza), zonas de clic, precarga (`preloadPages`). Las páginas
  de una doble página van en el DOM en orden de lectura y una RTL se pinta con
  `flex-row-reverse`: así Tab y los lectores de pantalla llegan antes a la
  primera.
- **Atajos**: `?` abre la hoja (`ShortcutsSheet.tsx`) en el lector y en la
  pantalla Manga (donde `/` lleva a la búsqueda). Lo que lista sale de
  `screens/manga/shortcuts.ts`, que tiene que decir lo mismo que los
  manejadores (`keyAction`, el `onKey` de `MangaReader.tsx`, `Sidebar`): si
  cambias una tecla, cámbiala en los dos sitios.
- **Teclado y foco**: cada bloque de la capa de texto es un `role="group"`
  enfocable ("texto n de N, página p", `data-block-page` + `data-block`; `[data-page]`
  es solo la página). Tab y las flechas (`blockStep`, `orderBlocks`: por página
  y luego por el orden de mokuro) recorren los bloques en pantalla; pasado el
  último, la flecha pasa la página. Enfocado, Intro busca en el diccionario
  (`openDictionaryForElement`), Ctrl+C y Ctrl+M actúan sobre él y Esc vuelve a
  la página. Un Tab que entra en una barra oculta la saca (solo con
  `:focus-visible`, no con un clic).
- **Rendimiento**: la tira vertical solo monta las páginas a una pantalla por
  encima y dos por debajo (`reader/stripWindow.ts`, como `lineWindow.ts` del
  texthooker), cada una en su offset dentro de un contenedor tan alto como el
  tomo. WebKit no tiene scroll anchoring (y el de Chromium se apaga con
  `overflow-anchor: none` para que los dos se porten igual): la tira recuerda
  qué página está arriba y a qué distancia, y la devuelve ahí cuando cambia la
  altura de las de encima. Pasar página mantiene la doble página anterior hasta
  que la nueva está decodificada (`decode()`, 250 ms como mucho) y
  `PageImage` solo enseña imágenes decodificadas. La precarga
  (`preloadPages`) son `manga_preload_pages` páginas por delante (4; Ajustes →
  Lector de manga → Avanzado, hasta 50) más la doble página anterior, en los
  dos modos; las que salen de esa ventana se sueltan. La tira de miniaturas
  usa `manga://strip` y `content-visibility`. En disco es la miniatura de
  siempre; en un tomo de servidor (`is_served_format`) **nunca se baja una
  página solo para encogerla**: si sus bytes ya están aquí (copia sin
  conexión o caché, `Remote::local_page_bytes`, que nunca pide nada) se hace
  la miniatura (`thumbs::strip_path`, aparte de `thumb`, cuya 0 es la portada
  sidecar; ETag `s`), y si no va la página tal cual (ETag `p`, la misma
  petición que el lector precarga). La rueda la mueve en horizontal (listener
  nativo no pasivo). La rejilla de la biblioteca monta las series de 120 en
  120 (`GRID_BATCH`).
- **Zoom y pan** (solo en los modos paginados; en la tira vertical Ctrl+rueda
  no hace nada): `reader/useZoomPan.ts` sobre la matemática pura de
  `reader/zoom.ts` (con tests). Ctrl+rueda acerca alrededor del puntero (un
  pellizco del touchpad llega como eso mismo: una rueda con Ctrl);
  Ctrl+arrastrar (⌘ en macOS, donde Ctrl+clic es el clic derecho) mueve; ya
  ampliada, la rueda o dos dedos mueven en vez de pasar página; Ctrl+0 / + / -
  desde el teclado, y Ctrl+flechas mueven una página ampliada un 20 % de
  la ventana, animado (`arrowPan`, `panStep`; sin zoom no hacen nada). De 1× a 6×; la página nunca deja ver su borde por dentro
  y un eje que aún cabe se queda centrado (`clampZoom`). La transformación
  va en una capa que envuelve `PagedView` (páginas y capa de texto escalan
  juntas) y se escribe **directamente en el DOM**, nunca como estado de
  React: cada evento de rueda repintaría el lector. Solo `zoomed` y el cursor
  son estado, y el porcentaje lo pinta `ZoomBadge` suscrito aparte. Los
  listeners son nativos y no pasivos en la raíz del lector (antes que los de
  React): así se puede impedir el zoom del webview y que la rueda pase además
  la página. Pasar página, cambiar de disposición o de ajuste vuelve a la
  página entera. Un Ctrl+clic nunca pasa página (`consumeClick`).
  El zoom se **anima** hacia su objetivo (`approach`, ~70 ms de constante;
  cada paso nuevo parte del objetivo, no del fotograma), el pan no (sigue al
  dedo; antes remata la animación, `settle`). Medido en WebView2 (Chromium
  157) con un touchpad de precisión en Windows: el pellizco **no** llega
  como pellizco sino como Ctrl+rueda de ±100 cada 140–700 ms, y dos dedos
  llegan como rueda de **un solo eje por gesto** (ni un evento con `deltaX`
  y `deltaY` a la vez), la emulación de Windows para apps sin gestos nativos.
  Lo del eje no se arregla desde la página (el otro eje no llega); Ctrl+
  arrastrar sí mueve en diagonal. Para medir otro equipo:
  `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333` al
  lanzar `npm run tauri dev` y un listener de `wheel` por CDP.
  `EditLayer` convierte el puntero a píxeles de la página dibujada (no de
  pantalla) e ignora Ctrl+arrastrar.
- **Paso de página y swipe** (solo en los modos paginados): la transición
  (`ReaderPrefs.transition`: curl, slide o none) y la distancia del swipe
  (`swipe_threshold`, % del ancho de la ventana, 0 = sin swipe) son globales.
  La matemática es pura y con tests (`reader/turn.ts`: qué borde se coge
  —en RTL, adelante es coger el borde izquierdo y llevarlo a la derecha—,
  `spreadBoxes` y el curl). El curl gira **una hoja**, cogida por la
  esquina más cercana a donde se pulsó (de arriba o de abajo; un clic, una
  tecla o el touchpad, la de abajo), que sigue a la mano en las dos
  direcciones: el pliegue es la mediatriz entre la esquina y donde está
  ahora (`foldAt`), y la esquina no se aleja del lomo más que el ancho de la
  hoja (`constrainCorner`). En doble página la hoja es la del lado que se
  pasa, su lomo es el centro y **su reverso es la página nueva del otro
  lado** (`backOf`: espejo sobre el lomo y luego sobre el pliegue, una
  rotación, así que se lee al derecho), que acaba exactamente donde se
  queda; debajo aparece la nueva de su lado. Si alguna de las dos dobles
  páginas tiene una sola página, se dobla todo el pliego sobre su borde
  lejano, y su reverso es papel blanco con la misma página al revés y
  tenue (la hoja reflejada sobre el pliegue, al 20 %), como se transparenta.
  Las sombras se apagan al acercarse la hoja al lomo (y al empezar): si no,
  siguen ahí el último fotograma y desaparecen de golpe. Al soltar un curl,
  la esquina sigue desde donde quedó (`released`, `progress` de 0 a 1 desde
  ahí): el progreso de un swipe largo ya pasa de 1 y el resto duraría 0 ms. Un único
  `TurnController` (fuera de React, como el zoom) dice qué giro hay en
  pantalla; solo lo pinta `TurnLayer` dentro de `PagedView`, con imágenes y
  sin capa de texto, opaco por encima de la vista, que debajo ya enseña la
  doble página nueva en el mismo sitio. Un clic, una tecla o la rueda giran
  cuando `PagedView` cambia de páginas (tras el `decode()`); un cambio de
  tomo, disposición o ajuste (`turnKey`) no gira. `useSwipe`: dedo, lápiz o
  ratón arrastrado de lado (el ratón no si empieza sobre un bloque de texto
  seleccionable; la barra superior, que sale con cualquier movimiento justo
  encima de las esquinas de arriba, también vale fuera de sus controles,
  `data-reader-topbar`) y dos dedos en el touchpad (rueda horizontal: gira al pasar
  el umbral, o se recoge 180 ms después del último evento); el giro sigue al
  dedo y soltarlo antes del umbral devuelve la página. El clic que cierra un
  swipe no pasa página (`consumeClick`). Ampliada, editando o en la tira no
  hay swipe. Con `prefers-reduced-motion`, sin animación.
- La sesión (`useMangaSession`) solo la lee `ClockMenu`, no `ReaderView`: su
  reloj cambia cada segundo y no debe repintar las páginas ni volver a
  registrar los atajos.
- **Portadas en orden** (`screens/manga/coverQueue.ts`): una tarjeta de la
  rejilla no pide su portada hasta estar cerca de la pantalla (un único
  IntersectionObserver, 240 px de margen) y entonces espera turno en una cola
  de 6 que sirve antes la posición más baja; si sale de la vista antes de su
  turno, lo cede (la que ya carga termina: va a la caché). Una portada ya vista
  en la sesión se pide al momento, o la transición de vuelta no tendría imagen.
  En Rust, las portadas y la miniatura 0 que hay que bajar de un servidor
  (WebDAV o extensiones) pasan por `protocol::FetchGate` (FIFO de 4, solo en
  fallo de caché): sin ella cada petición iba por su lado y llegaban de abajo
  arriba. Las páginas del lector nunca esperan ahí.
- **Secciones de la pantalla Manga**: **Mi biblioteca** (por defecto; "Seguir
  leyendo" + las series que el usuario añadió) y **Todas las series** (el
  catálogo de todas las fuentes, A–Z), con la última recordada
  (`manga:section`). Estar en la biblioteca es la tabla `manga_shelf` (sin
  clave foránea, como el progreso: sobrevive a un disco desenchufado) y
  `MangaSeries.in_library_at`; se cambia con `manga_set_in_library` (el
  marcador de la portada en Todas, que es hermano del enlace y no va dentro,
  y el botón de la ficha). Añadir una serie desde Extensiones también la mete.
  Clic derecho en una portada: "Seguir leyendo" ofrece ir a la serie,
  añadirla o quitarla de Mi biblioteca y quitarla de Seguir leyendo
  (`manga_hide_continue`, tabla `manga_continue_hidden` sin clave foránea:
  vuelve sola en cuanto se lee de nuevo, porque cuenta si el progreso es más
  nuevo que `hidden_at`); las de las rejillas, añadir o quitar de Mi biblioteca.
  El origen (Local/WebDAV/Extensiones) es un filtro más del panel, solo si hay
  más de uno; Extensiones (tienda y explorar) se abre desde el engranaje.
- **Cabecera de la pantalla Manga**: atajos, recargar (no en Extensiones), el
  anillo de sincronización si hay una en marcha y un solo botón de ajustes
  (`LibraryMenu.tsx`, menú con flechas/Home/End/Esc) con carpetas, servidores
  y extensiones (en Extensiones, solo sus ajustes). "Ajustes del lector" deja
  `settings:section = manga` y navega a Ajustes.
- **Progreso de sincronización WebDAV**: discreto, un anillo (`SyncRing`) en la
  cabecera (se ve desde cualquier sección) y en la línea de cada servidor con un
  "Listando 729 / 1.122" pequeño. Nunca en la ficha de una serie.
- **Orden y filtros** (`screens/manga/libraryView.ts`, puro y con tests, en la
  cabecera de la rejilla con `LibraryToolbar.tsx`): título A–Z/Z–A (colación
  numérica), último leído, añadido, más tomos; filtros de lectura (en curso,
  terminada, sin empezar: `seriesStatus`), texto, vínculo (vinculada, sin
  vincular y, solo en Mi biblioteca, con sugerencia) y origen. Todo en el
  cliente sobre la biblioteca ya cargada (1.000 series son unos ms); cada
  opción dice cuántas dejaría (`optionCounts`, solo con el panel abierto). Cada
  sección recuerda la suya en `localStorage` (`manga:library:view`, por
  defecto último leído; `manga:all:view`, por defecto A–Z; con try/catch).
- La insignia de una portada dice **mokuro** si algún tomo trae `.mokuro`
  (`MangaSeries.has_mokuro`) y **OCR** si el texto lo leyó la app.
- **Sugerencias de vínculo** (`manga/suggest.rs`, el bucle en
  `sync::spawn_manga_suggester`): para cada serie sin vincular, Rust busca su
  título limpio (`clean_title`: fuera corchetes y paréntesis —si todo el
  título va entre corchetes, como "[Oshi no Ko]", se queda lo de dentro—,
  marcas de tomo, rangos, `_`; "#Zombie…" conserva su `#` y "Mob Psycho 100"
  su número) en `/api/media/search` tipo manga y guarda el mejor resultado con
  similitud ≥ 0,6 (Dice por pares de caracteres sobre todos sus títulos y
  sinónimos, `score`) en `manga_link_suggestions` (con portada, `is_adult` y
  puntuación; `media_id NULL` = buscada sin nada bueno, se reintenta a los 30
  días). Solo se buscan series de **Mi biblioteca** o que se han leído
  alguna vez, más la que el usuario abre (la ficha la pone en
  `manga_suggest_priority`): un catálogo de mil series no son mil búsquedas.
  **Nunca vincula**: confirmar (`manga_confirm_suggestions`) pasa por
  `link_series`, el mismo camino que un vínculo a mano (`link_manga_series` +
  `session::series_linked`). Descartar guarda `manga_link_dismissed` (sin
  clave foránea, como el progreso) y pone en su lugar el siguiente resultado de
  la misma búsqueda, desde la caché. Ritmo (`Pace`): una búsqueda cada 1,5 s,
  pausas de 30 s→10 min ante 429 y de 15 s→10 min ante fallos, 30 min ante
  401/403; un aviso (`suggest_wake`) solo corta la espera cuando no había nada
  que hacer. Orden: las fichas abiertas (`manga_suggest_priority`,
  la última primero), luego lo último leído, luego por título. Cada título limpio se busca una vez
  (`manga_title_search`). Ajuste `manga_link_suggestions` (por defecto sí). La
  UI: tarjeta "¿Es esta?" en la ficha y, solo en Mi biblioteca, una marca en
  la portada y el filtro "con sugerencia", que cambia la rejilla por la revisión en bloque
  (`SuggestionReview`, cada pareja visible antes de confirmar). Una portada de
  NihongoTracker adulta se enseña difuminada.
- **Transiciones**: de una portada de la rejilla a su ficha y de vuelta, con
  View Transitions donde existen (`lib/viewTransition.ts` mira
  `document.startViewTransition`; nunca con `prefers-reduced-motion`) y un
  único `view-transition-name` (`manga-cover`) que `coverTransition.ts` pone a
  mano en la tarjeta justo antes. La espera por la portada nueva va con
  temporizadores: durante la transición no hay `requestAnimationFrame`. Sin
  la API, la ficha entra con `.manga-fade-in`; la ventana del lector funde su
  primera página (`.manga-reader-in`) y otro tomo abierto en ella cruza con
  una transición si la hay.
- **Capa de texto**: cajas escaladas desde `img_width`, `vertical-rl` si el
  bloque es vertical. Como el lector de mokuro (`TextBoxes.svelte` de
  ZXY101/legacy-mokuro-reader): la fuente es el `font_size` del bloque
  escalado, **sin encoger para caber en la caja** (`blockFontSize`; solo un
  bloque sin tamaño se ajusta), interlineado `1.1em`, `letter-spacing: 0.1em`,
  caja recortada a la imagen y una línea más larga que la caja sobresale. Si
  se ajusta a la caja, el texto queda más pequeño que el de la página y se sale
  de sus columnas. Cada línea va además en su sitio de la página
  (`linePlacements`, el rectángulo de sus `lines_coords`): apiladas desde el
  borde de la caja, las columnas que empiezan a otra altura se amontonan. Sin
  coordenadas para cada línea, fluyen desde el borde como antes. Estilos en `index.css` (`.manga-text-layer`, `data-mode`). El diccionario usa
  `src/hooks/useDictionaryHover.ts`, el mismo que el texthooker
  (`openDictionaryAt` para cualquier elemento). Ctrl+C sin selección selecciona
  el bloque y el evento `copy` escribe sus líneas unidas: no depende del
  permiso de portapapeles de cada webview.
- Los fondos del lector (`.manga-bg-*`) son colores propios en `index.css`, no
  tokens del tema: el papel sigue siendo papel en tema oscuro.
- **Seguimiento** (`manga/session.rs`): el lector solo dice qué tomo enseña
  (`manga_session_open`) y qué páginas hay en pantalla
  (`manga_session_pages`; las dos de una doble página, ninguna en la tarjeta
  final). El resto lo decide Rust en el tick del watcher
  (`session::tick`, sin red): una página cuenta tras
  `manga_page_dwell_secs` (3 s) en pantalla, con `count_japanese` de sus
  bloques, y **una sola vez** (`manga_page_read`, `INSERT OR IGNORE`). Sin
  texto cuenta la página pero no caracteres. Esa marca es lo único que se
  escribe dentro del tick (decide la cuenta); las líneas de la página las
  deja `step` en `Tracking::unsaved_lines` y `tick` las guarda en
  `spawn_blocking` tras soltar el lock (`store_lines`).
- **Cronómetro**: corre cuando está **armado** y el usuario está presente
  (con foco si `manga_pause_on_unfocus`, de `Runtime::reader_focused` y
  `WindowEvent::Focused` en `lib.rs`; sin inactividad,
  `manga_afk_timeout_secs` o, si es `None`, `afk_timeout_secs`). Se arma solo
  tras `manga_auto_start_delay_secs` de lectura si `manga_auto_start` (esos
  segundos no cuentan y mirar a otro lado reinicia la cuenta), o desde el menú
  del cronómetro (`ClockMenu`, el botón de la sesión en la barra del lector:
  `manga_clock_action` `start`/`stop`/`finish`). Armado, la ausencia lo pausa
  y vuelve solo; **detenido** por el usuario no vuelve hasta Iniciar o hasta
  que se activa `manga_auto_start` (activarlo es pedirlo). Cerrar una sesión
  ("Terminar y registrar" incluido) lo desarma: la siguiente arranca como
  cualquier otra (sola tras el retraso, o desde el menú). El tiempo se edita a
  mano en el menú (`manga_clock_set_elapsed`, `Tracking::set_elapsed`, hasta
  24 h; `clockTime.ts` lee `h:mm:ss`, `mm:ss` o minutos): sin sesión, crea una
  con ese tiempo, y el reloj sigue contando desde ahí. La lógica es pura (`Tracking::step`,
  `start_clock`, `stop_clock`, `finish_now`) y tiene tests. El estado
  (`MangaClock`: `running`, `paused`, `stopped`, `waiting` con
  `starts_in_secs`, `off`) existe aunque no haya sesión y viaja por
  `manga://clock` (`manga_clock_state` al cargar). Sus ajustes son un único
  componente (`MangaClockSettings`) que usan el menú y Ajustes → Lector de
  manga. Sus explicaciones siguen la regla de no sobreexplicar (Reglas del
  proyecto → Frontend): aquí solo qué es 0 y que las series sin vincular
  siguen yendo a Pendientes. Los números (`NumberSetting`) guardan
  al salir, con Intro o 500 ms después de escribir: guardar en cada tecla o
  paso de un slider va a Rust y vuelve, y se nota. El tiempo de permanencia de una página se para con el reloj. La
  sesión (`MangaSession`, `pause` = `unfocused`/`idle`/`stopped`) viaja en
  `TrackerSnapshot.manga` y por `manga://session`; la pintan la barra del
  lector y la tarjeta del Dashboard. La sesión no existe hasta el primer tick
  con el reloj en marcha. `manga://session` no sale cada segundo: si solo
  avanzaron `elapsed_secs`/`inactive_secs`, sale cada `SESSION_RESYNC_SECS`
  (15 s); cualquier otro cambio, y un tiempo editado a mano, al momento
  (`Tracking::changed`). Entre medias `useMangaSession` cuenta solo
  (`sessionAt`) mientras `counting`. El Dashboard no lo necesita: lee el
  snapshot del tracker.
- **Log** al cerrar el lector (`WindowEvent::Destroyed`), al pasar a otro tomo,
  al salir de la app (`RunEvent::Exit`) o tras `manga_idle_log_minutes` (10)
  con el reloj parado; al volver empieza otra sesión. `log_payload` es puro y
  cumple `logRules.ts` (`pages`/`chars`/`time`, `time` en minutos redondeados,
  `description` = "<serie> — <tomo>"); menos de medio minuto sin páginas nuevas
  se descarta. Va a Pendientes (`add_pending`, fuente `manga`) si
  `manga_confirm_before_log` (por defecto) **o si la serie no está vinculada**
  (sin `mediaId`); si no, al outbox. Vincular la serie mientras se lee
  actualiza la sesión (`session::series_linked`). `manga://session-ended`
  dice adónde fue. Los ajustes están en Ajustes → Lector de manga.
- **Líneas**: los bloques de una página que cuenta van a `text_lines` con
  `content_id` = el `mediaId` o `manga:<serie>`, id
  `manga:<tomo>:<página>:<bloque>` (el mismo bloque es siempre la misma
  línea) y `synced = 1`: son contexto local, **nunca** se empujan a la API del
  texthooker. No pasan por `texthooker::ingest`.
- **Minado** (`manga_mine_block`, botón sobre el bloque o Ctrl+M): guarda la
  línea, la mina y recorta en Rust la viñeta alrededor del bloque
  (`crop.rs`: caja escalada de `img_width` a la imagen real, margen del 60 %
  del lado mayor, mínimo 48 px) como PNG en `app_data_dir/mined/` con
  `set_mined_screenshot`. Una búsqueda en el diccionario desde un bloque lleva
  ese id de línea; `mine_dictionary_entry` la crea si la página aún no contó
  (`session::ensure_line`).
- **Discord**: tras la VN y antes del vídeo, misma política de `decide`. La
  lista negra mira el `mediaId` y `manga:<serie>`; una serie sin vincular es
  `Unresolved` (su título es el nombre de una carpeta) y `is_adult` viaja en
  la sesión desde `manga_series.is_adult`. Nunca se publica la portada local.
  Una serie de una fuente de extensión NSFW **o MIXED** se añade con
  `is_adult` y `source_adult`, y vincularla no lo quita
  (`link_manga_series` hace `MAX(?, source_adult)`; el comando relee el
  valor antes de avisar a la sesión).
- **WebDAV** (`manga/webdav/`, M3): mokuro-bunko o cualquier WebDAV. La
  fuente (`manga_sources.kind = 'webdav'`) guarda la URL sin credenciales; el
  `user:pass@` que se escriba en ella pasa a Basic. Las credenciales
  (`auth_json`: anónimo, Basic o Bearer, `webdav::client::Auth`) solo viven en
  Rust: `MangaSource.auth` dice su tipo y nada más, `Auth` no se formatea ni
  en `Debug`, y el formulario de edición manda `null` para conservarlas. Hay un
  test que serializa la biblioteca y la ficha con una contraseña puesta.
- **Listado**: `PROPFIND Depth: 1` (`propfind.rs`, quick-xml por nombre local;
  solo propstats `200`, solo hijos directos de la carpeta pedida, sin `..`; del
  `href` se toma solo la ruta, así que un listado nunca manda a otro host).
  Reglas de `layout.rs`: `mokuro-reader/` en la raíz es la biblioteca; cada
  carpeta, una serie (y la base misma si tiene CBZ); `<Vol>.cbz` + `<Vol>.mokuro`
  + `<Vol>.<img>` portada; `<Vol>.<capa>.mokuro` es una capa alternativa (se
  elige por tomo, `kv:manga:layer:<tomo>`); carpetas de imágenes = tomos. Ids:
  UUID v5 de `fuente + ruta` (`sync::series_id`/`volume_id`).
- **Sincronizar** (`sync.rs`) lista la base siempre y cada serie solo si cambió
  el ETag o la fecha de su carpeta (`manga_series.signature`), de 4 en 4, con
  progreso en `manga://webdav-sync`. Al abrir la pantalla, como mucho cada
  10 min; el botón de cada servidor fuerza la lista completa. Un CBZ cuya firma
  no cambia conserva su índice de páginas. Sin red no se borra nada: la fuente
  queda con `last_error = 'offline'` y lo que se vio por última vez. Cualquier
  petición de `remote.rs` que falle por red la marca así, y la siguiente que
  funcione la limpia (`set_manga_source_status`, que avisa solo si cambia).
- **Lectura** (`remote.rs`), por orden: copia sin conexión
  (`app_data_dir/manga/offline/<tomo>/`, tabla `manga_offline`, nunca se
  desaloja), caché, servidor. Un CBZ remoto se lee con `ranged.rs`: un
  `Read + Seek` por bloques de 512 KB pedidos con `Range` (comprobando
  `Content-Range` y el tamaño listado), así que `archive.rs` funciona igual que
  en disco y solo baja el directorio central. Las páginas no van por bloques:
  `archive::RemoteIndex` guarda en memoria (los últimos 4 tomos,
  `Remote::archive_index`) lo que el directorio dice de cada entrada (dónde
  empieza su cabecera local, tamaños), sacado del propio crate `zip` (un
  lector que, solo al indexar, contesta con una cabecera local vacía donde no
  hay bytes), y una página es **una** petición: cabecera + datos + 64 KB de
  margen (una segunda solo si la cabecera local es más larga). Los límites
  (bomba, 64 MB, nombres) se miran antes de pedir y otra vez al inflar con
  `read_page` sobre esos bytes. La página inflada se guarda en la caché
  (`<tomo>-p<entrada>`): enseñarla otra vez no pide nada. El índice
  (`pages_json`) se lee al abrir el tomo (`reader::open`); si el servidor
  responde 200 a un `Range`, se corta la respuesta y el error es
  `needs-download`: la UI lo descarga entero con progreso (`manga://download`)
  a la caché y lo abre. El `.mokuro`, las portadas y las páginas de carpetas
  se bajan enteros a la caché; al abrir la ficha de una serie remota
  (`manga_prepare_series`) se bajan sus `.mokuro`. La miniatura 0 de un tomo
  remoto es su portada sidecar, sin abrir el CBZ.
- **Caché** (`cache.rs`): `app_cache_dir/manga/webdav/`, LRU por fecha de
  modificación (una lectura la toca si la marca tiene más de 60 s,
  `TOUCH_AFTER`: dentro del mismo minuto el orden es aproximado, y leer y
  marcar es una sola apertura). Al pasar el límite se borra hasta el 90 %
  (`LOW_WATER`), para no recorrer la carpeta en cada escritura. Límite
  `manga_webdav_cache_mb` (2 GB),
  "vaciar" en Ajustes → Lector de manga. Las claves llevan la firma del
  archivo remoto: uno que cambia es otra clave y el viejo envejece solo.
- Todo es bloqueante y va en hilos de `spawn_blocking` (el protocolo, los
  comandos) con `block_on` dentro; nunca en el tick. Formatos de tomo nuevos:
  `remote-archive`, `remote-folder` (`store::is_remote_format`); su
  `source_ref` es la ruta remota, no un archivo. `protocol::page_bytes` y
  `mokuro::volume_text` reciben el `Remote` (`manga::Runtime::remote`).
- **Progreso con Mokuro Reader** (`progress.rs`, opt-in
  `manga_webdav_sync_progress`, porque escribe en el servidor): solo con el
  layout de bunko, en `mokuro-reader/volume-data.json`. Formato verificado en
  Gnathonic/mokuro-reader (`src/lib/settings/volume-data.ts`): claves =
  `volume_uuid` del `.mokuro` (recordado en `kv:manga:uuid:<tomo>`) más las
  secciones reservadas `series` y `tracking`; `progress` es la página desde 1,
  `lastProgressUpdate` decide quién es más nuevo y `deletedOn` es una lápida.
  Al abrir la ficha se trae lo más nuevo; al guardar progreso se escribe
  8 s después del último guardado, cambiando solo `progress`, `completed`
  (nunca a `false`) y `lastProgressUpdate` y conservando todo lo demás, con
  `If-Match` del ETag leído (o `If-None-Match: *` si no existía): si otro
  dispositivo escribió en medio, se relee y se reintenta una vez. Un archivo
  que no es JSON no se toca.
- **OCR integrado** (`manga/ocr/`, M4): detector
  `ogkalu/comic-text-and-bubble-detector` (int8, Apache-2.0; **nunca**
  comic-text-detector, que es GPL-3.0) → recorte por caja → manga-ocr
  (`onnx-community/manga-ocr-base-ONNX` + el `vocab.txt` de
  `kha-white/manga-ocr-base`). Lo corre ONNX Runtime a través de `ort`
  (`=2.0.0-rc.15`, `load-dynamic`, `api-23`: la API del runtime más viejo que se baja): **el runtime nunca se enlaza**;
  se carga de `app_data_dir/ocr/` tras volver a comprobar su SHA-256.
  Variantes: `int8` (por defecto) y `fp16` = encoder fp16 + decoder fp32,
  porque el decoder fp16 de la conversión no carga.
- El preprocesado y la decodificación copian a manga-ocr: gris→RGB, 224×224
  bilineal, `(x/255 − 0,5)/0,5`; beam search con su `generation_config`
  (4 haces, sin repetir trigramas, `length_penalty` 2, `early_stopping`) en
  `beam.rs` (puro, con tests); `text.rs` hace su `post_process` (`…`→`...`,
  `jaconv.h2z` de ASCII, dígitos y kana). El detector (export de RT-DETR)
  recibe la página a 640×640 en `[0,1]` y `orig_target_sizes` y devuelve ya
  cajas en píxeles. `layout.rs` (puro): clases 1 y 2 con `score ≥ 0,4`,
  duplicados fuera, vertical si la caja es más alta que ancha, orden RTL
  (filas que comparten ≥25 % de altura, de derecha a izquierda) y el texto
  repartido en columnas/líneas según la caja.
- El resultado es una página `.mokuro` en `manga_page_text` con engine
  `builtin`; `mokuro::volume_text` solo la usa donde el `.mokuro` no tiene
  página, y descarta texto cuyo `img_path` ya no es el de esa página. Una
  corrección a mano es `manual` y **gana** también al `.mokuro`; el OCR no la
  rehace nunca. `ocr_state` pasa a `ocr` cuando un tomo sin texto recibe la
  primera página; `MangaVolume.ocr_pages` cuenta las páginas guardadas.
- **Hilo propio** (`worker.rs`): cola con prioridad caja dibujada > páginas
  en pantalla > las siguientes > "Leer texto" del tomo, sin duplicados. El
  motor se carga con el primer trabajo y se suelta tras 5 min sin nada.
  Nunca en el tick ni en un worker de tokio. Execution providers en
  `platform` (`ocr_execution_providers`: DirectML en Windows, CoreML en
  macOS, nada en Linux): si el acelerador no arranca o falla una página,
  todo se reconstruye en CPU y se reintenta. En Windows `DirectML.dll` se
  precarga desde `ocr/` (`ocr_prepare_runtime`): la de System32 es vieja.
- Una página contada sin texto (el OCR llegó después) recibe sus caracteres
  y líneas una vez (`session::page_text_changed`, `fill_manga_page_chars`).
- **Descarga solo con consentimiento** (`download.rs`): el diálogo
  (`OcrInstallModal`) enseña qué se baja, licencias, tamaño, espacio libre
  (`sysinfo::Disks`) y carpeta. Cada archivo va a `.part`, se reanuda con
  `Range` y solo toma su nombre si tamaño y SHA-256 (fijados en `assets.rs`)
  coinciden; si no, se borra. ONNX Runtime 1.24.4 sale de los paquetes
  oficiales de Microsoft en nuget.org (`Microsoft.ML.OnnxRuntime`,
  `…DirectML` + `DirectML.dll` de `Microsoft.AI.DirectML` 1.15.4): se lee
  solo la entrada de este SO por rangos (cabecera local del zip + datos
  deflate). **Mac Intel** usa ONNX Runtime **1.23.2** (`osx-x64`,
  `RUNTIME_VERSION_OSX_X64`): la 1.24 ya no publica ese build. Necesita
  macOS 13.4+. Por ella `ort` va con `api-23` (un runtime más nuevo sirve
  una API más vieja; al revés no carga). La 1.23 no tiene kernel de CPU para
  el `ConvInteger` del encoder int8, así que allí la variante int8 es
  encoder fp16 + decoder int8 (`assets::recognizer_for`). "Eliminar
  modelos" borra todo; lo que siga cargado (Windows) se borra al arrancar
  (`.delete-pending`). Los modelos no van en la copia de seguridad.
- **UX**: cada tomo dice su texto (mokuro, listo, n de N, sin texto) y
  "Leer texto" lo procesa con "Leyendo x/y", cancelable, y notificación al
  acabar (`i18n::ocr_done_*`). El lector pide al vuelo las páginas en
  pantalla sin texto y las siguientes (`manga_ocr_auto`). Corrección a mano
  con E (`EditLayer`, `BlockEditor`): editar texto y dirección, volver a
  leer, borrar, y arrastrar para dibujar una caja, que el OCR lee al momento
  (`manga_ocr_region`). Se guarda por página (`manga_save_page_text`).
- **Exportar** (`export.rs`): `.mokuro` con todas las páginas (mokuro + OCR
  + correcciones; vacías con su tamaño si es local), junto al tomo local
  (`Vol.cbz`/`Vol/` → `Vol.mokuro`, pasa a ser su `.mokuro`) o subido junto
  al tomo WebDAV tras confirmar, con `If-None-Match: *` o `If-Match`; sin
  permiso de escritura el error es `read-only`. Conserva título y uuids de un
  `.mokuro` previo y recuerda el `volume_uuid` para el progreso de Mokuro
  Reader. Reemplazar exige una segunda confirmación.
- **owocr como motor** (`ocr/owocr.rs`, M5; Ajustes → Lector de manga →
  Motor de OCR: Integrado · Integrado rápido · owocr, `manga_ocr_engine`,
  `manga_owocr_port`).
  owocr (AuroraWright/owocr, GPL-3.0) es un programa que el usuario instala
  y arranca: la app **no** lo instala, no lo empaqueta ni copia su código;
  solo le habla por WebSocket, siempre a `127.0.0.1` (owocr escucha en
  `0.0.0.0`, pero las páginas nunca van a otra máquina). Protocolo
  verificado en owocr 1.26.8 (`run.py`: `WebsocketServerThread`,
  `OutputResult`; `ocr.py`: `OcrResult`): con `read_from=websocket
  write_to=websocket output_format=json` (puerto 7331), un mensaje binario
  es una imagen; contesta `True` al que la mandó (`False` en pausa) y el
  resultado, `json.dumps(asdict(OcrResult))`, va a **todos** los clientes,
  sin id. Si el motor falla no manda nada. Con `output_format=json` owocr
  se salta los motores sin coordenadas (`mangaocr`; `mangaocrs` sí las da);
  en modo texto el resultado es texto plano.
- Por eso **una petición en vuelo cada vez**: todo pasa por la cola del
  worker (también "Probar conexión", `Work::Probe`), se vacía lo que llegó
  antes de mandar, un resultado solo cuenta tras nuestro `True` y si su
  `image_properties` mide lo que nuestra imagen; lo demás se descarta.
  Timeout (60 s la página, 20 s la prueba) y, tras cualquier error, la
  conexión se tira para que un resultado tardío no caiga en la siguiente.
  Errores como códigos: `owocr-unavailable`, `-paused`, `-timeout`,
  `-no-coordinates` (llegó texto), `-bad-reply`. Salvo el timeout, vacían
  la cola con el error en `OcrStatus.error`, que la UI avisa una vez
  (`useOcrStatus`). **Nunca se cae al integrado** si owocr falla: el motor
  de cada trabajo es el de los ajustes al empezarlo (`choice`, con
  `blocking_read`, no un valor por defecto).
- Conversión (`to_page`, pura): un párrafo = un bloque, cada línea con sus
  cuatro esquinas en píxeles (la rotación se deshace en píxeles, como owocr
  la construye en `quad_to_bounding_box`), dirección del párrafo, de sus
  líneas o de su forma, columnas de derecha a izquierda, el orden de
  `layout::reading_order` y el `post_process` de manga-ocr. Se guarda con
  engine `owocr`; las correcciones (`manual`) siguen ganando. La caja
  dibujada va recortada con margen (su detector pierde lo que toca el
  borde) y solo cuentan las líneas con el centro dentro (`to_text`).
- `OcrStatus` lleva `engine`, `ready` (owocr, o el integrado instalado) y
  `usable`: la UI usa esos dos, no `installed`/`supported`, para pedir
  páginas. Con owocr no hay diálogo de descarga.
- **meikiocr como motor integrado** (`ocr/meiki.rs`; "Integrado
  rápido", `OcrEngine::Meiki`, engine `meiki` en `manga_page_text`).
  manga-ocr sigue siendo el de por defecto: meikiocr (rtr46/meikiocr,
  Apache-2.0) está hecho para videojuegos. Su código **no** está en la app:
  el pipeline de su `ocr.py` 0.3.5 se reimplementó en Rust. Modelos
  (**LGPL-3.0**, sin modificar, de los repos de rtr46 en commits fijados):
  `meiki.text.detect.v0.1.960x544` (líneas, D-FINE, 64 como mucho) y
  `meiki.text.rec.v0.960x32` / `.vertical.32x480` (el reconocimiento es una
  detección de caracteres: `char_codes` = código Unicode, caja y score).
  Entrada BGR en `[0,1]` (pasa el BGR de OpenCV tal cual), la imagen
  arriba a la izquierda de un lienzo negro y `orig_target_sizes` =
  `960/escala, 544/escala` para que las cajas salgan en píxeles; líneas con
  score > 0,5, caracteres ≥ 0,1, una línea más alta que ancha va al modelo
  vertical (piezas de 420 px que se solapan 64 si no cabe en 480), y en cada
  línea gana el carácter más seguro donde dos se solapan > 30 %.
- Dos cosas que meikiocr no hace y aquí sí, porque en manga hacen falta: una
  página más alta que 960:544 se detecta por **bandas** de esa forma que se
  solapan un 25 % (`bands`, `merge_lines`; entera encogía a un tercio y se
  perdían el texto pequeño y los pies), y las líneas se agrupan en bloques
  `.mokuro` (`blocks`: misma dirección, grosor parecido, a un carácter como
  mucho, la mitad de su largo compartida) **sin furigana** (`is_furigana`:
  < 60 % del grosor, pegada y dentro de su largo; contaría dos veces). Luego
  el `post_process` de manga-ocr y `layout::reading_order`. La caja dibujada
  se detecta con margen y cuentan las líneas con el centro dentro; si no hay
  ninguna, se lee la caja como una línea.
- Instalar y borrar van por motor (`assets::Models`, `OcrEngine::models`):
  el diálogo y "Eliminar modelos" son los del motor elegido (los de
  manga-ocr con owocr); el runtime se comparte y solo se borra cuando no
  queda ningún modelo del otro. `OcrStatus` dice `manga_ocr_installed` y
  `meiki_installed`. `.delete-pending` lista nombres y al arrancar solo se
  borran esos (y solo si son archivos conocidos del OCR).
- Probar el OCR de verdad: los tests `#[ignore]`
  `ocr::download::…downloads_the_real_files` (`NTDC_OCR_FETCH_DIR`, con
  `NTDC_OCR_MODELS=meiki` los de meikiocr),
  `ocr::engine::…reads_a_real_page` y
  `ocr::meiki::…reads_a_real_page_with_meikiocr` (`NTDC_OCR_DIR`,
  `NTDC_OCR_PAGE`, `NTDC_OCR_EXPECT`) y, con un owocr arrancado a mano,
  `ocr::owocr::…reads_a_real_page_with_owocr` (`NTDC_OWOCR_PORT`,
  `NTDC_OCR_PAGE`, `NTDC_OCR_EXPECT`). Nunca guardes modelos ni runtime en
  el repo.
- **Extensiones** (`manga/suwayomi/`, M6): fuentes de Tachiyomi/Mihon
  (tienda Keiyoushi) a través de Suwayomi-Server, en dos modos
  (`manga_ext_mode`): **gestionado** o **URL propia**. Cada modo es una fila
  de `manga_sources` (`suwayomi-managed`, `suwayomi-custom`, `kind =
  'suwayomi'`) con sus credenciales en `auth_json` (Basic, como WebDAV);
  `ExtStatus` no lleva URL, puerto ni credenciales (hay un test). Verificado
  contra **v2.4.2366** (introspección del esquema, `ConfigModule.kt`,
  `ApplicationRootDir.kt`, `ExtensionStoreMutation.kt`, `JavalinSetup.kt`).
- **Gestionado**: nada se descarga ni arranca antes del diálogo
  (`ExtInstallModal`: qué, tamaño, espacio, carpeta, licencias, que las
  extensiones son código de terceros). `install.rs` baja el jar y el JRE de
  Temurin de este SO/arquitectura (`platform::java_runtime_target`) con
  `ocr::download::fetch` (reanudable, SHA-256 fijado en `assets.rs`, el del
  JRE es el que publica Adoptium) y desempaqueta el JRE (zip en Windows,
  tar.gz si no) por una carpeta temporal, rechazando rutas que salgan; `.ready`
  lleva el checksum. Todo en `app_data_dir/suwayomi/` (`bin/`, `jre/`,
  `data/` = `rootDir`, `server.log`). Actualizar la versión es un PR que
  cambia `assets.rs`.
- **Arranque** (`process.rs`): `-Dsuwayomi.tachidesk.config.server.<clave>`
  manda sobre su `server.conf` (y `rootDir` solo se lee así): `ip=127.0.0.1`,
  puerto libre al azar, `systemTrayEnabled`, `initialOpenInBrowserEnabled`,
  `webUIEnabled` y `kcefEnabled` (sin Chromium) a `false`,
  `authMode=BASIC_AUTH` con usuario y contraseña aleatorios,
  `globalUpdateInterval=0`, `backupInterval=0`, `-Djava.awt.headless=true`,
  `java.io.tmpdir` dentro de `data/`. Los argumentos van en un `@archivo`
  (0600, se borra al responder) para que la contraseña no salga en la lista
  de procesos; Suwayomi no la escribe en su `server.conf`. Sin ventana en
  Windows (`platform::hide_child_window`, `CREATE_NO_WINDOW`). Espera a
  `aboutServer` (hasta 180 s); un servidor que dejó un cierre brusco
  (`server.pid`) se para antes. Se arranca solo al usar extensiones
  (`Service::connect`, bajo un `tokio::Mutex`), se para tras
  `manga_ext_idle_minutes` sin uso (hilo `suwayomi-idle`; servir una página
  cuenta como uso), al cambiar de modo y en `RunEvent::Exit`.
- **Tienda**: al arrancar el gestionado se añade Keiyoushi
  (`addExtensionStore` con el `index.pb` que nombra su `repo.json`, y el de
  `raw.githubusercontent.com` si GitHub no responde); a un servidor propio
  solo si el usuario pulsa el botón. Los errores GraphQL llegan con 200 y una
  traza en `errors[].message`: se registran y son `SwError::Server`, nunca
  se enseñan.
- **Lo que ve la UI** (`catalog.rs`): NSFW y MIXED se filtran **en Rust**
  salvo `manga_ext_show_adult` (por defecto no), también al instalar,
  explorar, abrir o añadir (`adult-hidden`). Imágenes por token opaco
  (`manga://…/ext/<token>`, `Service::image_token`, uuid v5 de fila + ruta);
  Rust solo pide rutas `/api/v1/…` del mismo servidor (`graphql::server_path`,
  también para las páginas) y sin redirecciones.
- **Biblioteca** (`library.rs`): serie = `manga_series` (`source =
  'suwayomi'`, `source_ref` = id de Suwayomi), capítulo = volumen
  `suwayomi-chapter` (`store::is_served_format`; `is_remote_format` sigue
  siendo solo WebDAV, así que el progreso de Mokuro Reader y la exportación
  `.mokuro` no los tocan). Ids: uuid v5 de fila + id. Las rutas de página
  (`fetchChapterPages`) se guardan en `pages_json` al abrir el capítulo
  (`Remote::ensure_index`); las páginas salen de la copia sin conexión, la
  caché de WebDAV o el servidor (`Remote::chapter_page`). "Leer" un capítulo
  añade la serie (la sesión necesita una para el log). Sesión, logs, minado
  y OCR funcionan igual; el texto OCR se guarda por capítulo. "Descargar"
  guarda las páginas en `manga/offline/<capítulo>/` (sin depender de que el
  servidor siga, a diferencia de la descarga propia de Suwayomi).
- Probar Suwayomi de verdad: `suwayomi::tests::runs_the_real_server`
  (`#[ignore]`; `NTDC_SWY_DIR`, `NTDC_SWY_JAR`, `NTDC_SWY_JRE`,
  `NTDC_SWY_EXT`, `NTDC_SWY_QUERY`). Nunca guardes el jar, el JRE ni sus
  datos en el repo.
- **Amigos inmersos** (`share_activity`, `sync::immersion_presence`, pura y
  con tests): VN, luego manga, luego vídeo, cada uno con la misma política
  que Discord (`discord::vn_privacy`, `manga_privacy`, `anime_privacy`, que
  `decide` también usa): lista negra = nada, adulta (o portada adulta en una
  VN), sin vincular o modo genérico = solo "Inmersión en japonés". La lista
  negra se aplica aunque Discord esté apagado. El cuerpo lleva `source:
  "desktop"`, `mediaId` (solo con el título visible) y `titleHidden` (true
  cuando el título es el genérico). El perfil web de NihongoTracker usa los
  mismos datos: con `titleHidden` solo muestra el verbo y el tiempo.
- Un servidor que rechaza las credenciales (`last_error = 'unauthorized'`)
  cuenta como uno caído en la ficha (`unreachableReason`): "Leer" solo ofrece
  lo descargado y el aviso dice por qué. Los contadores pasan por
  `formatCount` o `{{count, number}}`, con el separador de miles del idioma.

### Obras detectadas sin registrar

`detect.rs` sugiere lo que el usuario juega sin entrada en la biblioteca. Solo
corre cuando no hay una sesión de la biblioteca y nunca crea sesiones ni logs
por su cuenta: cuenta el tiempo con la ventana en primer plano (sin AFK), y al
minuto guarda un candidato en `detected_works` y lo busca en NihongoTracker
fuera del tick. Pendientes lo enseña arriba (`components/DetectedWorks.tsx`).
Vincular crea el `VnApp` (con `is_adult` e `is_adult_image` del resultado,
por Discord) y una fila de Pendientes con los minutos contados; "No es una obra"
marca `ignored = 1` y la fila se queda para no volver a sugerirlo.

- Qué es candidato lo decide `detect::classify`, pura y con tests: lista negra
  (`engines::BUILTIN_BLACKLIST`), exes auxiliares (launcher, config, unins…),
  reproductores (`players::lookup`) y programas de la carpeta de Windows
  quedan fuera. `engines::detect` puntúa: nombre del exe 40, archivos del motor
  junto al exe 20 y clase de ventana 25 (solo si ya hubo otra señal). Mínimo 20.
  La clase solo existe en Windows (`WindowInfo::class`).
- Un emulador (`emulators.rs`) con un juego en el título es un candidato
  `game` con clave `<exe>#<id del juego>`. La biblioteca acepta esas claves:
  `Observed::runs` exige además una ventana del emulador con ese juego, así que
  cada juego de Ryujinx es una entrada distinta. Las claves sin `#` siguen igual.
  Usa `emulators::split_key` donde haga falta el nombre del proceso.
- Steam (`steam.rs`, raíces en `platform::steam_roots`): el nombre del
  manifiesto es mejor texto de búsqueda que el título de la ventana. Los juegos
  de Steam sin motor de novela solo se sugieren con `auto_detect_steam_games`.
- Ajustes: `vn_auto_detect` (activado) y `auto_detect_steam_games`. Ignorar o
  limpiar la lista llama a `detect::ignored_changed`, que hace que el bucle
  relea su copia.

### Alta manual con las señales de la detección

`inspect_program` lee un archivo elegido (`path`) o un proceso abierto (`pid`)
con las mismas señales que `detect.rs`: motor (`engines::detect` con el
listado de la carpeta y la clase de ventana), nombre de Steam, juego de un
emulador (clave `<exe>#<id>`) y título de la ventana. Si el archivo está
abierto, usa también su ventana. `program_guess::guess` (pura y con tests)
decide la clave, el tipo (Steam sin motor es `game`; lo demás, `vn`) y el
texto de búsqueda: nombre de Steam, título limpio, la primera carpeta no
genérica sobre el exe y, al final, el nombre del exe. Marca `helper` para
lanzadores e instaladores.

- `VnAppModal` ofrece "Elegir el archivo del juego" y "Elegir un programa
  abierto" al añadir. Rellena el proceso y la ruta, busca en NihongoTracker y
  elige el primer resultado, con hasta 4 más para cambiar. Sin resultados
  abre la búsqueda. Al editar no cambia la obra elegida. Con un lanzador
  conserva el proceso ya escrito. El resto de campos va en "Más opciones".
- `list_processes` añade `engine` a los procesos con ventana y los pone
  primero, así el selector enseña antes las VN.

### Biblioteca y marcas del heatmap

`library_progress` (`library_progress.rs`) lee
`GET /api/users/:username/immersionlist` y devuelve, para cada obra de la
cuenta de cualquier tipo, su título, portada (`adult` según `isAdultImage`),
estado, minutos, caracteres, episodios, número de logs y fechas de primer log
(`firstLogDate`), último log y fin. Los campos nuevos tienen `serde(default)`
para leer copias antiguas del KV. Como la lista web, deja fuera los logs
privados. Guarda la última respuesta en el KV (`library:progress`) y la
devuelve con `cached: true` sin conexión.

- La biblioteca (`screens/Library.tsx`) cruza las VN y los juegos registrados
  con esas cifras por tipo e ID (`lib/library.ts`, puro y con tests). Ordena
  por más leídas, recientes o A a Z en los dos sentidos, filtra por tipo y
  estado, y marca "Leyendo ahora" con el `exe` de la sesión de VN. Las
  tarjetas siguen el estilo de la biblioteca de manga (portada 2:3, título y
  tiempo debajo, menú contextual con Jugar, hooker, editar y borrar). Con
  `launch_path`, la portada entera es un botón que inicia la obra y muestra
  un círculo de play en el centro al pasar el ratón, como Seguir leyendo. Sin
  cuenta ni copia, las tarjetas salen sin cifras.
- El heatmap del inicio (`ActivityOverview.tsx`) usa `dayMarks`: un punto el
  día del primer log de una obra y una bandera el día en que se terminó, con
  el color de su medio (`MEDIA_TYPE_COLORS`; la novela ligera usa el de
  lectura). La bandera gana cuando coinciden. Las casillas de la leyenda las
  ocultan y se guardan en `dashboard:heatmap-marks`. `heatmapLayout` muestra
  53 semanas con celdas de hasta 20 px cuando caben, y si no, menos semanas
  de 12 px. El tooltip de un día con marcas lista hasta 4 obras con portada
  (desenfocada si es adulta), título, qué pasó ese día y sus cifras totales.
  Usa el modo ancho de `useChartTooltip` (tercer argumento de `show`). La pantalla Estadísticas usa el mismo `Heatmap` sin marcas.

### Jugar desde la biblioteca

`launch_work` decide con `launcher::plan` (pura): la herramienta de idioma
elegida en la obra (`VnApp::launcher`: `le` o `ntlea`, rutas en
`Settings::locale_emulator_path` y `ntlea_path`) gana a Steam; si no, un juego
dentro de una biblioteca de Steam sale por `steam://rungameid/<id>`, y si no,
`launch_program`, que arranca el programa **en su propia carpeta** (muchos
motores leen sus archivos y escriben las partidas en la carpeta de trabajo).
Los errores son claves de `library:errors.*` que la UI traduce. El selector solo aparece en Windows.

El instalador no trae ninguna herramienta de idioma: las dos inyectan una DLL
y los antivirus las marcan a menudo. `locale_tools.rs` busca `LEProc.exe` y
`ntleas.exe` hasta dos niveles bajo las carpetas habituales (`default_roots`)
y la sección Novelas rellena las rutas vacías al abrirse. Locale Emulator se
puede descargar con un botón: versión 2.5.0.1 fijada por tamaño y SHA-256
(`LE_SHA256`), extraída en `<appdata>/tools/locale-emulator` sin
`LEUpdater.exe` ni `LEInstaller.exe`. Un archivo que no coincide no se guarda.
NTLEA no tiene licencia, así que solo se detecta y se enlaza a su página de
releases. Para comprobar la versión fijada: `LE_ZIP=<zip> cargo test --lib
the_real_release -- --ignored`.

### Sección y ruta de las VN

`title_parser::parse` (adaptado de shiori) lee del título de la ventana una
sección ("Chapter 3", "Yoshino Route", "共通ルート"). `VnSession::observe_title`
la guarda en `section` y recuerda la última sección y la última pista de ruta
(`RouteHint`: `Common`, `True` o `Named`) aunque el título la pierda. Discord
muestra la sección solo en una presencia completa, porque puede nombrar a una
heroína. Al cerrar la sesión, la descripción del log es "título · sección" y el
payload lleva la pista local `_route` (`{"kind":"common"|"true"|"named","name"}`).

`sync::deliver` resuelve la pista con `vn_routes::resolve_for_log` contra
`GET /api/vn-routes/media/:mediaId`, en este orden: ruta existente con el mismo
nombre normalizado (NFKC, minúsculas, espacios, como `normalizeVnRouteName` del
backend), personaje por `name` u `original` (crea su ruta `main` con
`reuseExisting`), ruta común. Una ruta en disputa (score 0 o menos) no se crea
de nuevo. Nunca crea rutas `other`. La ruta nunca cuesta el log: un fallo de la
consulta envía el log sin ruta, y un 400 `vnRoute.*` se reintenta una vez sin
`vnRoute` con la misma `Idempotency-Key`. `api::create_log` quita `_route`.

En Pendientes, `VnRouteField` (dentro de `LogForm`) pide `vn_route_choices` y
ofrece la ruta detectada, "Sin ruta" o una ruta existente. Vacío conserva la
pista, `none` envía `_route: null` y un ID envía `vnRoute`. `keep_route_hint`
aplica esa regla en `confirm_pending` y `update_outbox`. Sin pista, el campo
empieza en la ruta del último log (`myLastRouteId`), como el formulario web.

### Capturas

`screenshots::take` captura la ventana activa con `platform::capture_window`
(xcap en Windows y macOS) y guarda un PNG y una miniatura JPEG en
`<datos>/screenshots/<AAAA-MM>/`. La fila de la tabla `screenshots` lleva la
obra: la sesión de VN si el pid coincide, si no la entrada de la biblioteca por
exe (las de emulador no, porque un exe tiene muchos juegos), si no el título de
la ventana. Nunca captura la ventana del propio companion
(`errors.ownWindow`). El atajo global es `Settings::screenshot_shortcut`
(vacío = apagado). Si no se puede registrar, `save_settings` vuelve al atajo
anterior y devuelve `screenshots:errors.shortcut` al final.

La pantalla `/screenshots` agrupa por día local y filtra por obra. El editor
(`ScreenshotEditor`, lógica pura en `lib/imageEdit.ts` con tests) recorta,
difumina y pone texto en un canvas, y exporta con `encodeUnder`: primero baja
la calidad y luego el tamaño hasta caber en el límite. `export_image` solo
escribe PNG, JPEG o WebP en la ruta del diálogo de guardar, y
`delete_screenshot` solo borra archivos dentro de `screenshots/`
(`screenshots::owns`). No hay clips de vídeo: harían falta un codificador y
ffmpeg.

### Personajes y notas

Los personajes de una VN (`mediaId` `v<n>`) salen de NihongoTracker, no
de VNDB: `GET /api/vn-routes/media/:mediaId` (el mismo que usan las rutas)
trae los que el backend copia del volcado de VNDB, con nombre, original,
imagen e `isAdultImage` (difuminada, como las portadas adultas).
`characters::parse` (puro, con test) deja fuera los de spoiler grave
(`spoiler` 2). No hay alias. Caché de un día en `vn_characters` (JSON por
VN); sin red, la copia vieja. Las notas propias
(persona, lugar, cosa; nombre, lectura, nota) van en `notebook_entries` por
`content_id`, para cualquier obra. `work_characters` devuelve las dos cosas
(`characters.rs`); se editan en el panel Personajes del texthooker
(`CharactersModal`).

- `lib/nameMatch.ts` (puro, con tests) decide qué buscar: de los personajes
  solo nombres en japonés de 2+ caracteres (el original sin espacio y sus
  partes); una nota gana a un personaje con el mismo texto y una de un kanji
  cuenta. `nameSpans` coge el más largo, sin solapes.
- El resaltado es la **CSS Custom Highlight API** (`useNameHighlights`,
  `::highlight(vn-name)` en `index.css`): no toca el DOM, así que convive con
  `JitenText` y con los offsets de `textHitAtPoint`. Donde el webview no la
  tiene, no hay subrayado. Va en las líneas del texthooker (`.th-line-text`)
  y en el overlay de lectura (`[data-names]`).
- Pasar el ratón sin Shift/Alt por un nombre abre `NameCard` a los 250 ms (el
  diccionario es con Shift/Alt). Los manejadores de las líneas son
  `useCallback`: `LineItem` está memoizado y la pantalla repinta cada segundo.

### Exportar las líneas

`export_lines` (Ajustes → Copias, `line_export.rs`, puro y con tests) escribe
todas las líneas hookeadas (no los bloques de manga) según la extensión: `.csv`
con las columnas de exSTATic (`uuid,given_identifier,name,line,time`; `uuid` es
un UUID v5 del `content_id`, porque exSTATic agrupa por obra; `time` en segundos
epoch con fracción) o `.json`. El identificador es el exe de la biblioteca y el
nombre su título (o el de `text_state`); sin ellos, el `content_id`.

### Diagnóstico

`diagnostics.rs` es el `log::Log` de la app (instalado al principio de `run`):
nuestro crate desde `info`, los demás desde `warn`, en un anillo de 300 líneas y
en `app_log_dir/companion.log` (al pasar de 1 MB pasa a `companion.old.log`).
**Cada línea se redacta antes de guardarse** (`redact`: claves, `Bearer`, JWT,
credenciales y query de una URL, correos, el usuario en rutas y cadenas opacas
largas; un hash hex se queda). `debug_report` (Ajustes → Avanzado) es Markdown:
sistema, monitores, capacidades, hook, OCR, Jiten, ajustes y las últimas 50
líneas. Los ajustes van por `settings_summary`: números y booleanos tal cual,
texto solo "set"/"empty" salvo `SAFE_STRINGS`, y fuera cualquier campo con
key/token/secret/password/auth en el nombre (hay un test).
`debug_bundle_save` mete el informe y el log en un zip.

### Novedades tras actualizar y resumen semanal

`updater::install` guarda la versión y las notas (`updater:installed` en el KV)
antes de instalar. Al arrancar esa versión, `WhatsNewModal` las muestra una
vez y `dismiss_whats_new` lo apunta en `updater:whats_new_seen`. La regla es
`whats_new_for` (pura, con test).

`WeeklyRecap` (Inicio) compara esta semana hasta hoy con toda la semana
pasada usando `user_stats` con rango `custom`, así que funciona también con la
copia local sin conexión. Las semanas empiezan en `weekStartsOn` de la cuenta
(`lib/weeklyRecap.ts`, con tests).

### Copia de seguridad

`export_database` hace `VACUUM INTO` (copia consistente aunque haya WAL) y
`restore_database` copia el archivo encima de la conexión viva con la API de
backup de SQLite, la migra y **reinicia la app**, para que ningún bucle siga con
los datos viejos. Antes guarda la actual como `companion.before-restore.sqlite3`.
Rechaza cualquier archivo sin las tablas `kv`, `vn_apps` y `outbox`. La copia
lleva la clave de API (los ajustes viven en `kv`); los diccionarios y las
capturas no van dentro.

### Eventos Rust → frontend

`tracker://state`, `vn://started`, `vn://ended`, `texthooker://line`,
`texthooker://status`, `texthooker://timer`, `outbox://changed`,
`pending://changed`, `settings://changed`, `log://celebration`,
`streak://reminder`, `streak://open-log`, `streak://auth-required`,
`discord://status`, `updater://available`, `updater://progress`,
`manga://library-changed`, `manga://reader-open`, `manga://session`,
`manga://session-ended`, `manga://clock`, `manga://webdav-sync`, `manga://download`,
`manga://ocr-status`, `manga://ocr-page`, `manga://ocr-progress`,
`manga://ext-status`, `manga://suggestions`, `stats://local-copy`,
`jiten://status`, `jiten://word-state`. Están
centralizados en `src/lib/ipc.ts` (`events`).

`log://celebration` lleva el `celebration` y los `newAchievements` que devuelve
`POST /api/logs`; lo emite `sync.rs` al entregar del outbox, así que un log que
se encoló sin conexión celebra igual cuando por fin sale.

## Reglas del proyecto

### Rust

- **Nada de bloquear el tick del watcher.** Las llamadas de red van en
  `tauri::async_runtime::spawn` (ver `request_media` y `flush_later`). Un
  `.await` de red dentro de `tick()` congela la detección.
- No mantengas un `RwLockReadGuard` de tokio vivo a través de un `.await` que
  pueda necesitar el write lock.
- `State<'_, AppState>` no vive más que la función: liga los guards a un `let`
  antes de devolver valores derivados.
- Todo lo que salga a la red pasa por `sync.rs`; los comandos no llaman a
  `ApiClient::create_log` directamente.
- El código específico de un SO va en `platform/`: una función nueva se
  implementa en `windows_impl`, `linux_impl`, `macos_impl` **y** `stub`. El resto
  del código no puede asumir Windows.
- Lo que cada SO puede observar lo dice `platform::capabilities()`, y la UI lo
  enseña en Ajustes → Seguimiento. Si algo no se puede saber (el foco en
  Wayland), se asume el caso favorable: un juego que exige foco no contaría nunca.
- Los nombres de proceso salen de `platform::process_key`, no de
  `Process::name()`: en Linux `name()` es el `comm` truncado a 15 caracteres y un
  juego de Wine se llama `wine64-preloader`. La biblioteca, el watcher y el
  minado tienen que usar la misma clave.
- Desde Windows no se puede compilar la app para Linux o macOS (GTK y los SDK),
  pero `platform/` sólo depende de crates en Rust puro: se comprueba con un crate
  que lo incluya por `#[path]` y `cargo check --target x86_64-unknown-linux-gnu`
  / `aarch64-apple-darwin`. La app entera la compila el CI en los tres sistemas.

### Frontend

- daisyUI v5 + Tailwind v4. **Nunca interpoles clases** (`btn-${x}`): Tailwind
  escanea el texto fuente. Usa los mapas de `components/ui/Button.tsx`.
- Clases eliminadas en daisyUI v5 que no deben aparecer: `input-bordered`,
  `select-bordered`, `textarea-bordered`, `form-control`, `label-text`,
  `tabs-boxed`, `card-compact`. `loading` no es un modificador de `btn`.
- Solo dos elevaciones: `shadow-sm` y `shadow-lg`. Superficies con `surface`,
  `surface-muted` o `surface-raised`, nunca `bg-base-100 rounded-lg border` a mano.
- Colores por tipo de media: siempre desde `src/constants/mediaColors.ts`. Fuera
  de ahí, tokens semánticos de daisyUI, no la paleta cruda de Tailwind.
- Iconos de `lucide-react`, dimensionados por className (`w-4 h-4`), nunca con
  la prop `size`.
- Añadir un comando Rust implica: `commands.rs` → `invoke_handler` en `lib.rs`
  → wrapper en `src/lib/ipc.ts`. Los tres pasos, siempre.
- Un struct que Rust manda a la UI lleva
  `#[cfg_attr(test, derive(ts_rs::TS), ts(export))]` y su tipo TS sale de
  `src/lib/bindings/` (reexportado en `types.ts`), nunca copiado a mano. Tras
  cambiarlo, `npm run bindings` y commitear el resultado: el CI falla si
  `bindings/` no coincide. Solo queda escrito a mano lo que Rust no tipa
  (respuestas de la API que pasan como `Value`, objetos hechos con `json!`).
- Los campos obligatorios de un log por tipo están en `src/lib/logRules.ts` y
  los usan el registro rápido y el editor de la cola (`LogForm`).
- **No sobreexpliques la UI.** El título, la etiqueta o el propio control ya
  dicen lo que hacen. Un texto de ayuda (subtítulo, hint, descripción) solo va
  donde dice algo que no se puede deducir ni ver (qué significa 0, adónde va un
  log). Nunca para repetir la etiqueta ni para describir un comportamiento
  obvio, como qué filtros afectan a un gráfico. Vale para cualquier pantalla,
  no solo Ajustes. En la duda, sin texto.
- **Ningún texto visible se escribe a pelo.** Todo pasa por `useTranslation` y
  vive en `src/i18n/locales/en` y `.../es`; las dos carpetas tienen que tener
  exactamente las mismas claves (lo comprueba `npm run check:i18n` en el CI).
  Inglés es el idioma de respaldo.
- Los textos que enseña Rust (bandeja, notificaciones) están en
  `src-tauri/src/i18n.rs` y hay que mantenerlos a mano en los dos idiomas. El
  menú de la bandeja se reconstruye en `save_settings` al cambiar de idioma.

## Contrato con el backend de NihongoTracker

Detalles verificados contra `E:\Coding\NihongoTracker\Backend` que es fácil
equivocarse:

- **Auth**: cabecera `x-api-key`, comprobada antes que la cookie JWT
  (`middlewares/authMiddleware.ts`). La cookie es `httpOnly` + `sameSite: strict`
  y no sirve para un cliente nativo.
- **CORS**: allowlist fija (`localhost:5173` y el dominio de producción). Por eso
  las peticiones salen desde Rust con `reqwest` y no desde el webview.
- `POST /api/logs` exige **`description`** siempre, aunque el esquema la tenga
  como opcional. Devuelve **200**, no 201.
- El `xp` que envíe el cliente se ignora: lo recalcula el middleware
  `calculateXp`. Para estimar, `POST /api/logs/preview-xp`.
- Los errores de validación de mongoose llegan como `{ message: "Validation
  Error: <rutas>", fields: { ruta: motivo } }` (los servidores anteriores, solo
  `"Validation Error"`). `api.rs` añade los motivos al mensaje que ve la cola.
  Igualmente valida en el cliente (`logRules.ts`).
- Campos obligatorios por tipo: `anime` → `episodes`; `vn` → `chars` o `time`;
  `manga`/`reading`/`book` → `pages`, `chars` o `time`; `video`/`movie`/`audio`
  → `time`. `time` siempre en **minutos**.
- `mediaId` es el `contentId` de la media, no un ObjectId: AniList numérico para
  anime/manga, `v<n>` para novelas visuales, `igdb-<id>` para juegos,
  `gbooks-<id>` para libros.
- `/api/media/search` usa la ortografía `tv_show` (con guion bajo) mientras que
  el tipo de log es `tv show` (con espacio). Conversión en `api::search_type_for`.
- No hay endpoint de lote: cada log es una petición. `POST /api/logs` acepta
  `Idempotency-Key` (`[a-zA-Z0-9._:-]{1,128}`) y ante una clave repetida
  devuelve el log que ya creó; mandamos el id del outbox. Que un episodio no se
  registre dos veces sigue siendo cosa nuestra (`watch_history` en SQLite).
- `GET /api/users/:username/immersionlist` agrupa por tipo (`vn`, `game`,
  `anime`, …). Cada obra trae `contentId`, `totalTime` en minutos,
  `mediaStatus`, `completedAt`, `lastLogDate` y `firstLogDate` (este último
  desde diciembre de 2026; un servidor anterior no lo manda y las obras no
  marcan su inicio).
- Texthooker: `POST /api/texthooker/:contentId/lines` espera `charsCount`,
  mientras que el formato de socket de la web usa `japaneseCount`.

## Al tocar la detección

- El parser tiene tests en `parser.rs`. Si añades un formato de nombre, añade el
  caso ahí antes de tocar la lógica.
- Los reproductores nuevos van a la tabla `PLAYERS` de `players.rs`, con sus
  sufijos de título y, si aplica, su título en reposo en `IDLE_TITLES`.
- La posición real manda sobre el tiempo transcurrido: `AnimeSession::ready`
  usa `position/duration` cuando el reproductor la da y solo cae al reloj si no.
  Un reproductor nuevo con API se añade a `playback::probe`, no al watcher.
- El sondeo de posición sale del tick (`request_playback`) con un `AtomicBool`
  que impide que se acumulen sondas si el reproductor tarda.
- **Fushi** (Flutter + libmpv embebido) titula su ventana siempre "Fushi" y no
  lee `mpv.conf`, así que `fushi.rs` lee su `fushi.db` en solo lectura mientras
  el proceso `fushi` corre: `video_books` (`video_path`, `last_position_ms`,
  `last_played_at`, que escribe cada segundo de reproducción) y la preferencia
  `video_duration_ms_<bookUid>` (codificada `i:<ms>`). Lo presenta como un
  `MediaPlayer` del bus de medios. Sin escritura en 5 s = pausa; un Fushi en
  pausa mantiene una sesión pero nunca la abre. La base está en
  `%APPDATA%\Fushi\Fushi` (macOS `app.fushi.reader`) o, si el usuario movió los
  datos, en `<flutter.data_root>/support` según su `shared_preferences.json`.
  Es su esquema interno, no una API: si cambia, la consulta falla en silencio.
- `mpv_config.rs` configura el IPC de mpv por el usuario, **siempre tras
  confirmar** (aviso en la tarjeta de anime del Dashboard si mpv lleva 5 s sin
  dar posición, `needsMpvSetup`, y botón en Ajustes). Elige el `mpv.conf` que
  mpv lee: `portable_config` junto al ejecutable en marcha, si no
  `%APPDATA%\mpv` (`mpv.net` para mpv.net), `$XDG_CONFIG_HOME/mpv` o
  `~/.var/app/io.mpv.Mpv/config/mpv` si el proceso es un Flatpak (exe bajo
  `/app`), cuyo socket va en `$XDG_RUNTIME_DIR/app/io.mpv.Mpv/` porque su `/tmp`
  es privado. Un `input-ipc-server` de nivel superior que ya exista **manda**:
  se adopta su ruta en vez de reescribirlo. Si no, añade la línea con un
  comentario antes del primer perfil y guarda el original una sola vez como
  `mpv.conf.before-nihongotracker`. mpv solo lo lee al arrancar: hay que
  reiniciarlo. IINA no lee `mpv.conf` por defecto y no se sondea.
- El conteo de caracteres debe seguir siendo solo kana + kanji
  (`texthooker::count_japanese`), igual que `countJapaneseCharacters` en la web,
  o las estadísticas dejarán de cuadrar con el sitio.
- Las dos entradas del texthooker (WebSocket y portapapeles) terminan en
  `texthooker::ingest`. Cualquier filtro nuevo va ahí, no duplicado en cada
  camino. El del portapapeles además exige que la copia lleve japonés, o cada
  Ctrl+C acabaría siendo una línea.
- `texthooker_skip_echoes` (apagado por defecto, `line_echoes.rs`) quita las
  copias y partes de una línea que llegan justo después (un hook que lee
  varios búferes, un juego que redibuja el cuadro o varios hilos a la vez). Por obra guarda las líneas
  aceptadas de los últimos 3 s (12 como mucho) sin espacios. Una línea es copia
  si es igual, si está dentro de una reciente, o si contiene una reciente con 10
  caracteres más como mucho (el nombre del personaje). Se comprueba al final de
  `ingest`, así una línea rechazada por otro motivo no oculta sus copias. Una
  línea fusionada que llega antes que sus partes se queda.
- El filtro de chino (`texthooker_filter_chinese`, `text_filters::drop_chinese`)
  es global, pero cada obra de la biblioteca puede activarlo o desactivarlo
  para sí (`vn_apps.filter_chinese`, `NULL` = el global; lo consulta `ingest`
  por `content_id`). Juzga línea a línea: con kana nunca es chino; sin kana, solo si tiene 4+ kanji
  y una marca china (`CHINESE_MARKERS`) o 12+ kanji. Las marcas excluyen a
  propósito kanji de cabeceras japonesas (都, 過, 着…): añade casos al test
  antes de tocar la lista. Una línea con kana puede traer la traducción pegada
  (「え…」“啊……”): `drop_glued_chinese` se queda desde la frase del primer kana
  hasta el cierre de la del último, y quita lo de los lados si es chino. Un
  “…” pegado a un 「…」 basta; si no, hace falta una marca o 10+ kanji.
  Además, en un tramo sin kana basta un carácter que **Shift-JIS no pueda
  escribir** (`is_foreign_han`: chino simplificado, 啪, 咚…; salvo
  `JAPANESE_OUTSIDE_SHIFT_JIS`, 剝 頰 𠮟…), también entre dos frases japonesas
  o tras la última 、. Lo escrito solo con kanji comunes se reconoce por
  `CHINESE_WORDS` (上午, 然后…) o por la forma: tras un 。 japonés, un tramo sin
  kana ni corchetes que cierra como frase propia (`is_mirrored_translation`;
  las codas japonesas como 了解 están en `JAPANESE_CODAS`). Una línea china
  conserva la frase japonesa corta que la encabece (夜。晚上。). Para medir un
  volcado real: el test `#[ignore]` `dumps_a_filtered_sample`
  (`NTDC_FILTER_SAMPLE`, `NTDC_FILTER_OUT`); no guardes el volcado en el repo.
- `text_filters::normalize` limpia antes que nada lo que el motor deja y ningún
  juego dibuja (portado de kimochi, GPL-3.0): `hook_text::strip_controls`,
  `strip_markup` (etiquetas, ruby en todas sus formas, `{w}`, `[r]`, códigos de
  RPG Maker), `translations::japanese_only` (líneas con sus traducciones, como
  Senren＊Banka) y `collapse_repeated_sentences` (frases dibujadas varias veces;
  va siempre, con el filtro de repeticiones apagado también). `rpgmaker.rs`
  resuelve `\N[n]` con `data/Actors.json` en `native_hook` antes de limpiar.
  En `ingest`, el texto hookeado (no el portapapeles) pasa por
  `hook_text::typewriter_lines`: los fotogramas de un texto que se escribe letra
  a letra dan su frase, y una pieza que continúa la última línea (sin sincronizar,
  menos de 5 s) la **reemplaza** (`texthooker://line` lleva `replaces`). Una línea
  hookeada de más de `MAX_LINE_CHARS` (300) es un backlog y se descarta.
- Los códigos de motor que el hook arrastra (`$d`, `$w`, `$n` = salto de línea,
  con sus `＿`) se quitan siempre en `text_filters::normalize`, con o sin el
  filtro de chino. Un `$` seguido de una palabra o un número se queda.
- `src/screens/Texthooker.tsx` es un port de `HookerScreen.tsx` de la web: mismo
  layout, mismas clases (`th-root`, `th-topbar`, `th-line-item`…), mismas
  opciones de fuente y tema, mismo cronómetro anclado a reloj de pared. Si
  cambias algo ahí, compáralo con el original antes.
- El estado del cronómetro vive en los dos lados: la UI lo lleva y lo replica en
  `AppState::hooker_timer_active` con `hooker_set_timer_active`, porque la
  ingestión en Rust necesita saberlo para los ajustes de "en pausa" y de
  arranque automático.
