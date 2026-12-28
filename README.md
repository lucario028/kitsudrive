# kitsuDrive

Cliente para Linux (interfaz en español) para explorar y descargar archivos desde [OpenList](https://github.com/OpenListTeam/OpenList), **Google Drive** y **KumoYami**. La interfaz web se llama **kitsuDrive**.

## Instalar en Debian 13 (Trixie)

En un Wyse, un mini PC u otra máquina con Debian 13:

```bash
sudo bash install-debian13.sh
```

El script es idempotente. Comprueba que el sistema sea Debian 13, instala las herramientas del NAS, monta los discos de datos en `/srv/hdds`, y deja kitsuDrive, Samba y MiniDLNA como servicios. Si no pasas un binario, compila el proyecto.

```bash
sudo bash install-debian13.sh --binary ./openlist-descargas
sudo bash install-debian13.sh --port 8090 --nas-root /srv/hdds
sudo bash install-debian13.sh --with-desktop
sudo bash install-debian13.sh --with-wyse-reboot-fix
sudo bash install-debian13.sh --no-samba --no-dlna
sudo bash install-debian13.sh --force
```

- `--binary` instala un ejecutable ya compilado.
- `--port` y `--nas-root` cambian el puerto y la carpeta de los discos.
- `--with-desktop` instala XFCE y XRDP.
- `--with-wyse-reboot-fix` añade `reboot=efi` al GRUB del Dell Wyse 3040.
- `--no-samba` y `--no-dlna` omiten esos servicios.
- `--force` permite continuar si el sistema no es Debian 13.

Al terminar, el instalador muestra la URL `http://<IP>:8090`, el recurso `\\<IP>\hdds` y el puerto DLNA `8200`. El token de acceso se crea en el equipo; no forma parte del repositorio. WireGuard es opcional: copia `deploy/debian13/wg0.conf.example` a `/etc/wireguard/wg0.conf`, sustituye los marcadores y activa `wg-quick@wg0`. No subas claves, tokens ni `wg0.conf`.

Los archivos de esa instalación están en `deploy/debian13/`: el montaje automático, las reglas udev, los servicios systemd, MiniDLNA, el recurso Samba `[hdds]` y la plantilla de WireGuard.

El uso principal es la **interfaz web** del modo `--serve`: una PWA instalable, oscura y pensada para el navegador del PC y del teléfono, sobre VPN y DNS propio. El mismo binario sigue abriendo la aplicación de escritorio cuando se ejecuta sin `--serve`.

## Qué hace

- Cambia entre las fuentes **OpenList**, **Google Drive** y **KumoYami**, con perfiles guardados para cada una. Cada fuente conserva su propia sesión, perfil activo y exploración: cambiar de pestaña no desconecta a las demás.
- Al abrir la aplicación o al elegir una fuente con perfil guardado, prueba la conexión sola, muestra **Conectando…** y carga el listado. Si ya estaba conectada, vuelve a mostrarla como **Conectado**.
- Las colas pueden descargar a la vez desde OpenList, Google Drive y KumoYami. Cada tarea usa el cliente y las credenciales de su propia fuente, aunque cambies de pestaña.
- Se conecta a cualquier URL base de OpenList (`http` o `https`), con acceso de invitado, usuario/contraseña (y código 2FA opcional) o token.
- Inicia sesión en Google Drive con OAuth 2.0 de escritorio (PKCE) y alcance de solo lectura. En la PWA se importa el JSON de Google Cloud o una sesión exportada, y el código OAuth se pega a mano cuando el servidor corre en un equipo remoto.
- Se conecta a KumoYami por URL o por código de servidor, con Device Login (Patreon SSO, passkey, 2FA o contraseña), token Bearer o usuario y contraseña si el servidor lo permite.
- Abre enlaces o identificadores de carpetas y archivos compartidos de Drive, y rutas o enlaces de KumoYami.
- Navega **Mi unidad**, **Compartidos conmigo** y **Unidades compartidas** en Drive, y **Archivos** y **Biblioteca** en KumoYami.
- Resuelve accesos directos de Drive y recorre carpetas de forma recursiva conservando su estructura.
- Exporta documentos nativos de Google (Docs, Hojas, Presentaciones) a formatos de Office o PDF.
- Navega carpetas con migas de pan, atrás, subir, actualizar, filtro y búsqueda.
- Pide la contraseña cuando una carpeta de OpenList o de KumoYami está protegida.
- Permite seleccionar varios archivos y carpetas; la barra inferior muestra la selección, la cola de destino, **Descargar** y **Deseleccionar**.
- Maneja **varias colas con nombre**. Cada cola tiene su propio destino, su propio límite de descargas paralelas y su propio grupo de trabajadores, así que dos colas pueden escribir a discos distintos al mismo tiempo. Las colas aceptan archivos de OpenList, Google Drive y KumoYami.
- Detecta unidades montadas (`lsblk`, `/proc/mounts` y `statvfs`): punto de montaje, etiqueta, dispositivo, sistema de archivos y espacio libre/total.
- Deja elegir un disco detectado, una subcarpeta o cualquier carpeta con el diálogo nativo del sistema (o el explorador integrado).
- Muestra progreso por archivo y por cola, velocidad, tiempo restante, pausa, reanudación, cancelación y reintento.
- Reanuda con HTTP Range usando un archivo temporal `.part` y renombra de forma atómica al terminar.
- Recuerda colas y tareas pendientes o pausadas en los directorios XDG.
- **Explorar** usa todo el ancho. La barra inferior muestra la cola de destino, la proyección de espacio de esa unidad y **Descargar**.
- **Colas** abre siempre su propia pantalla. En ventanas anchas hay dos paneles: lista y resumen de disco a la izquierda, detalle de la cola a la derecha. En ventanas estrechas el mismo contenido se apila.
- La pestaña **Colas** muestra descargas activas y pendientes, y una marca si alguna unidad proyecta llenarse.
- El espacio libre se recalcula en segundo plano. La proyección resta lo pendiente de todas las colas que escriben en el mismo disco y lo seleccionado en Explorar. Si una carpeta o un archivo no tiene tamaño, el aviso indica que la cifra es un mínimo. El botón de agregar sigue disponible aunque la unidad vaya a llenarse.

## Requisitos

- Linux x86_64 con entorno gráfico (X11 o Wayland).
- Bibliotecas habituales de escritorio: `libxkbcommon`, `libxkbcommon-x11`, `libGL` y `libX11`. En Debian/Ubuntu: `sudo apt install libxkbcommon0 libxkbcommon-x11-0 libgl1 libx11-6`.
- Una instancia OpenList accesible por HTTP o HTTPS, una cuenta de Google Drive o un servidor KumoYami.
- `xdg-open` para abrir el navegador durante el inicio de sesión de Google o el Device Login de KumoYami (Patreon SSO).
- Para **compilar**: Rust 1.83 o superior, y las bibliotecas de desarrollo habituales de X11/Wayland/OpenGL.

El binario de lanzamiento no necesita Rust ni Python.

## Servidor web y PWA

En el mini PC o NAS:

```bash
./openlist-descargas --serve --bind 0.0.0.0:8090 --nas-root /srv/hdds
```

`--serve` no abre ventana ni inicializa X11, Wayland ni OpenGL. Si falta el token, se crea en el directorio de configuración (`api_token`, modo `0600`). También se puede fijar con `OPENLIST_DESCARGAS_API_TOKEN`.

Abre `http://<host>:8090` en el navegador, pega el token y, en el teléfono, usa **Agregar a pantalla de inicio**. La PWA se llama **kitsuDrive** y tiene **Archivos**, **Cloud**, **Descargas**, **Actividad** y **Ajustes**. En la raíz de **Archivos** cada disco muestra el espacio libre y, junto a la barra, la temperatura (`38 °C`) o **En reposo**. `GET /api/v1/nas/drives` incluye `power_state` y `temperature_c` opcionales: la temperatura se lee con `smartctl -n standby -A -j` (y `-d sat` si hace falta) y el reposo con `hdparm -C`, sin despertar un disco dormido, con una caché de unos 25 segundos. El menú del disco abre el informe SMART a pantalla completa, **Dormir disco**, **Despertar disco** y **Desmontar seguro**.

En **Archivos** puedes copiar, cortar y pegar entre discos. `POST /api/v1/nas/copy` y `POST /api/v1/nas/move` aceptan `{ sources, dest_dir, conflict }` y devuelven un `job_id`. `GET /api/v1/nas/jobs` recupera las copias y movimientos activos, en cola y recientes aunque recargues la página, con velocidad actual e historial de muestras. El progreso de uno se consulta en `GET /api/v1/nas/jobs/{id}`, se cancela con `POST /api/v1/nas/jobs/{id}/cancel` y el historial terminado se limpia con `POST /api/v1/nas/jobs/clear`. En el mismo disco, mover usa `rename`; entre discos copia por bloques, verifica y borra. **Actividad** tiene las pestañas **Copias y mover** y **Extracciones**. **Descomprimir** extrae `.zip`, `.rar`, `.7z` y `.part1.rar` en segundo plano, de una en una. `GET /api/v1/extractions` informa el progreso y `POST /api/v1/extractions/{id}/cancel` cancela una espera o mata el proceso activo. **Emitir** manda video, audio o imagen a un televisor DLNA o a un Chromecast de la red local. El televisor lee el archivo por una URL temporal `/api/v1/cast/stream/...` con Range y sin el token principal.

Al abrir un video del NAS, la pantalla previa ocupa el viewport, muestra un indicador mientras `ffprobe` carga y preselecciona el primer audio y el primer subtítulo sin reproducir. **Reproducir** abre el reproductor a pantalla completa. En Android, escritorio y webOS el stream sigue siendo el MP4 fragmentado de `/api/v1/nas/media/stream`. En iPhone e iPad la app detecta el dispositivo y usa HLS nativo (`POST /api/v1/stream/hls/start` y la lista `.m3u8`) sin ningún control extra. **¿Problemas al reproducir?** ofrece transcodificar en vivo o preparar un MP4 con `POST /api/v1/stream/pretranscode`. Los saltos son de 10 segundos, se acumulan si se pulsan seguidos y muestran `+10 s`, `+20 s`, `+30 s`. El estilo de subtítulos tiene vista previa en el reproductor y en **Ajustes**. **Cloud** agrupa Google Drive, OpenList y KumoYami; la configuración de cada cuenta vive ahí, no en **Ajustes**.

La API para automatizar está en `/api/v1/openapi.json`. Todas las rutas `/api/v1/*` piden `Authorization: Bearer <token>`, salvo `GET /api/v1/health`, el propio OpenAPI y el flujo temporal de emisión. `?token=` solo vale para reproducir o descargar un archivo del NAS.

Para descomprimir hace falta `7z`, `unrar`, `unar` o `unzip` en el sistema.

## Uso rápido

Si ya tienes el ejecutable y quieres la ventana de escritorio:

```bash
chmod +x openlist-descargas
./openlist-descargas
```

Para instalarlo en tu usuario (menú de aplicaciones incluido):

```bash
chmod +x packaging/install.sh
./packaging/install.sh
```

Luego abre **Descargas OpenList** desde el menú o ejecuta `openlist-descargas`.

La barra superior muestra el origen activo, un punto de conexión y las pestañas **Explorar**, **Colas** y **Configuración**. Las URLs, tokens, Client ID, secretos y botones de OAuth o Device Login viven solo en **Configuración**.

### Conectar a OpenList

1. Abre **Configuración**.
2. En la tarjeta **OpenList**, escribe la URL, por ejemplo `http://192.168.1.20:5244`.
3. Elige **Invitado**, **Usuario** o **Token**.
4. Pulsa **Conectar**.
5. Si quieres, guarda un perfil con un nombre.

El token se envía en el encabezado `Authorization` tal como lo espera OpenList (sin el prefijo `Bearer`). El acceso de invitado no envía token.

### Conectar a Google Drive

Google permite crear credenciales OAuth de escritorio sin costo. Hazlo una sola vez:

1. Entra a [Google Cloud Console](https://console.cloud.google.com) e inicia sesión con tu cuenta.
2. Crea un proyecto o elige uno existente.
3. Abre **APIs y servicios → Biblioteca**, busca **Google Drive API** y pulsa **Habilitar**.
4. Abre **APIs y servicios → Pantalla de consentimiento de OAuth**. Elige **Externa**, completa el nombre de la aplicación y agrega tu cuenta de Gmail como usuario de prueba.
5. Abre **APIs y servicios → Credenciales → Crear credenciales → ID de cliente de OAuth**.
6. Elige el tipo **Aplicación de escritorio** y crea el cliente.
7. Copia el **Client ID** y el **Client Secret**, o descarga el archivo `credentials.json`.

En la aplicación de escritorio:

1. Abre **Configuración** y la tarjeta **Google Drive**.
2. Pega el Client ID y el Client Secret (el secreto permanece oculto; usa **Mostrar** si hace falta), o pulsa **Importar credentials.json**.
3. Si necesitas el recordatorio de estos pasos, pulsa **Ayuda OAuth**.
4. Guarda un perfil con un nombre.
5. Pulsa **Iniciar sesión**. Se abre el navegador del sistema; acepta el acceso de solo lectura.
6. La aplicación captura sola la respuesta en `http://127.0.0.1` (puerto local temporal) y guarda los tokens.

En la PWA (`--serve`):

1. Abre **Configuración → Google Drive**.
2. Pulsa **Importar archivo JSON** o pega el contenido. Se acepta el JSON oficial (`installed` o `web`) y una sesión exportada con `refresh_token` / `access_token`.
3. Pulsa **Conectar con Google Drive**, autoriza en la pestaña de Google y, si el servidor es remoto, pega la URL de redirección o el código y pulsa **Completar conexión**.
4. **Probar conexión** reutiliza la sesión guardada. **Desconectar / Borrar credenciales** limpia Client ID, secreto y tokens.
5. En **Cloud → Google Drive** están **Mi unidad**, **Unidades compartidas** y **Compartidos conmigo** como carpetas, más la búsqueda y el enlace compartido.

El alcance solicitado es `https://www.googleapis.com/auth/drive.readonly`. Los tokens de acceso se renuevan solos cuando caducan. La API de este flujo está en `/api/v1/openapi.json` (`/api/v1/gdrive/*`).

### Conectar a KumoYami (Patreon SSO)

KumoYami expone la [API v1](https://kumoyami.com/en/docs/api) en `https://tu-servidor/api/v1/`. Todas las rutas terminan en `/`; sin esa barra el servidor responde `308`. La aplicación envía `Accept-Language: es` y, cuando hay sesión, `Authorization: Bearer <token>`.

1. Abre **Configuración** y la tarjeta **KumoYami**.
2. Pega la URL de Archivos (y la de Biblioteca si es distinta) **o** escribe el código del servidor, por ejemplo `BCDF-GHJK`, y pulsa **Resolver código**. El directorio `https://licenses.kumoyami.com/v1/directory/<CÓDIGO>` devuelve `urls.files` y `urls.library`.
3. Pulsa **Conectar** para leer `/api/v1/info/` (módulos `files`, `library`, `signIn.device`, `signIn.patreon`, `signIn.password` y acceso anónimo).
4. Para entrar con Patreon SSO:
   1. Pulsa **Entrar con Patreon / código**.
   2. La aplicación llama `POST /api/v1/auth/device/` con `{ "action": "start", "device": { "name": "Descargas OpenList", "platform": "linux" } }`.
   3. Muestra el `userCode` y abre `verificationUriComplete` (o `verificationUri`) con `xdg-open`.
   4. En el navegador inicia sesión con Patreon SSO, passkey, 2FA o contraseña y aprueba el dispositivo.
   5. La aplicación consulta `{ "action": "poll", "deviceCode": "..." }` cada `interval` segundos hasta `"status": "approved"`. El token Bearer dura 60 días y se guarda con permisos `0600`.
5. También puedes pegar un token Bearer, o usar usuario y contraseña si el servidor lo permite.
6. **Cerrar sesión** llama `POST /api/v1/auth/logout/` y borra el token local.

En la PWA (`--serve`):

1. Abre **Configuración → KumoYami**.
2. Pega la URL de Archivos (y la de Biblioteca) **o** resuelve el código del servidor.
3. Pulsa **Conectar con Patreon (KumoYami)**. Se abre la página de aprobación en otra pestaña y se muestra el código y el enlace directo por si el navegador bloquea ventanas emergentes.
4. Entra con Patreon SSO y aprueba el dispositivo. Si el servidor es remoto y el navegador intenta volver a `127.0.0.1`, pega la URL de redirección, el código o el token y pulsa **Completar conexión**.
5. También puedes pegar un token Bearer manual. **Probar conexión** reutiliza la sesión guardada. **Desconectar / Borrar credenciales** limpia el token.
6. En **Cloud → KumoYami** la sesión se reconecta sola, se listan Archivos y Biblioteca, se puede buscar y enviar descargas a cualquier cola junto con OpenList y Google Drive.

La API de este flujo está en `/api/v1/openapi.json` (`/api/v1/kumoyami/*`).

En **Explorar**, KumoYami ofrece **Archivos** y **Biblioteca**, más el botón compacto **Abrir enlace compartido**.

### Abrir un enlace compartido de Drive

En **Explorar**, con Google Drive activo, pulsa **Abrir enlace compartido**, pega cualquiera de estas formas y pulsa **Abrir**:

- `https://drive.google.com/drive/folders/<ID>`
- `https://drive.google.com/drive/u/0/folders/<ID>`
- `https://drive.google.com/open?id=<ID>`
- `https://drive.google.com/file/d/<ID>/view`
- el mismo enlace con `?resourcekey=...`
- el identificador crudo del archivo o carpeta

Si es una carpeta, se lista su contenido. Si es un archivo, se agrega a la cola seleccionada.

También puedes usar los botones **Mi unidad**, **Compartidos conmigo** y **Unidades compartidas**.

Los documentos nativos de Google se descargan exportados: Documentos a `.docx`, Hojas a `.xlsx`, Presentaciones a `.pptx` y dibujos a `.pdf`. Google limita esas exportaciones a 10 MB.

### Descargar

1. Crea o elige una cola en **Colas**.
2. En **Editar** o **Nueva cola**, selecciona el disco o punto de montaje y la carpeta de destino.
3. Ajusta las descargas paralelas con el control `- N +` (1 a 32). El cambio aplica de inmediato a esa cola.
4. En **Explorar**, marca archivos o carpetas. Aparece la barra inferior con la selección, la cola de destino, **Descargar** y **Deseleccionar**.

Cada cola puede pausarse, reanudarse, renombrarse, limpiar tareas terminadas o eliminarse. Una misma cola puede recibir archivos de OpenList, Google Drive y KumoYami.

En **Configuración → Preferencias generales** puedes fijar la carpeta de descarga predeterminada, las descargas paralelas por cola y el comportamiento si el archivo ya existe.

## Dónde se guardan los datos

Sigue la especificación XDG:

| Dato | Ruta habitual |
| --- | --- |
| Perfiles y preferencias | `~/.config/openlist-descargas/config.json` |
| Tokens de Google Drive | `~/.config/openlist-descargas/gdrive-tokens.json` |
| Tokens de KumoYami | `~/.config/openlist-descargas/kumoyami-tokens.json` |
| Colas y tareas | `~/.local/share/openlist-descargas/queues.json` |

Los archivos se crean con permisos `0600`. Las contraseñas, tokens de OpenList, Client Secret, tokens de Google y tokens Bearer de KumoYami se guardan en esos archivos locales; protégelos como cualquier credencial de tu sesión.

Al reiniciar, las tareas que estaban descargando vuelven a pendiente y pueden reanudarse desde el `.part`. Las tareas de Drive conservan el identificador, la clave de recurso y el tipo MIME. Las de KumoYami conservan la ruta remota de Archivos o Biblioteca.

## Compilar

```bash
cargo build --release
./target/release/openlist-descargas
```

También puedes usar:

```bash
./scripts/build-release.sh
```

El ejecutable queda en `target/release/openlist-descargas` y una copia en `dist/`.

## Pruebas

```bash
cargo test
```

Las pruebas de integración levantan servidores HTTP simulados compatibles con OpenList, Google Drive API v3 y KumoYami API v1. Cubren autenticación, listado, contraseñas de carpeta, paginación, encolado recursivo, colas concurrentes con límites propios, reanudación Range, detección de montajes, análisis de enlaces de Drive, renovación OAuth, carpetas compartidas, accesos directos, reintentos ante `401` y `429`, consulta de `/info/`, resolución de código de directorio, Device Login (inicio, espera y aprobación), el flujo web de Patreon (`start`, `exchange`, `status` sin secretos y `disconnect`), listado y búsqueda de Archivos y Biblioteca, desbloqueo, redirecciones firmadas y descargas Range de KumoYami.

## API de OpenList utilizada

Comprobado contra el código y la documentación de OpenList:

- `POST /api/auth/login` — usuario y contraseña; responde un JWT.
- `GET /api/me` — usuario actual; sin token corresponde al invitado si está habilitado.
- `POST /api/fs/list` — listado; `password` para carpetas protegidas; `per_page: 0` pide el listado completo en OpenList.
- `POST /api/fs/get` — metadatos, `sign` y `raw_url`.
- `POST /api/fs/search` — búsqueda por palabras clave.
- Descarga por `raw_url`, con respaldo en `/d/ruta?sign=` y `/p/ruta?sign=`. Se siguen redirecciones. El token solo se envía al mismo host de OpenList, no a un CDN externo.

## API de Google Drive utilizada

- OAuth 2.0 de escritorio con PKCE (`S256`) y redirección loopback.
- `GET /drive/v3/about` para identificar la cuenta.
- `GET /drive/v3/files` con `supportsAllDrives=true` e `includeItemsFromAllDrives=true`, paginado con `nextPageToken`.
- `GET /drive/v3/files/{id}` con `supportsAllDrives=true`.
- `GET /drive/v3/drives` para unidades compartidas.
- Descarga con `alt=media&supportsAllDrives=true&acknowledgeAbuse=true` y encabezado `Authorization: Bearer`.
- Exportación de documentos nativos con `files.export`.
- Las claves de recurso se envían en `X-Goog-Drive-Resource-Keys` cuando el enlace las incluye.

## API de KumoYami utilizada

Documentación pública: [https://kumoyami.com/en/docs/api](https://kumoyami.com/en/docs/api).

- `GET https://licenses.kumoyami.com/v1/directory/<CÓDIGO>` — resuelve `urls.files` y `urls.library`.
- `GET /api/v1/info/` — módulos y métodos de inicio de sesión.
- `POST /api/v1/auth/device/` — Device Login (`start` / `poll`) para Patreon SSO, passkey, 2FA o contraseña.
- `POST /api/v1/auth/password/` (con respaldo en `/auth/login/`) y `POST /api/v1/auth/logout/`.
- Archivos: `GET /api/v1/files/list/`, `/files/search/`, `/files/download/`, `POST /files/unlock/`.
- Biblioteca: `GET /api/v1/libraries/`, `/browse/?library=`, `/title/?path=`, `/search/`, `/downloads/`, `POST /unlock/`.
- Medios firmados: `/api/v1/media/<kind>/?path=...&ks=...` (sin encabezado de autorización).
- Los listados y las respuestas de descarga se leen de forma flexible (`items`, `entries`, `files`, `list`, `data`, `url`, `downloadUrl`, `signedUrl`, redirecciones `302`/`307` o flujo binario directo). Los errores `{ "error", "code" }` se muestran en la interfaz.

## Atajos

- `F5`: actualizar el listado.
- Doble clic en una carpeta: entrar.
- Clic en una fila: seleccionar o quitar de la selección.
- `Enter` en el campo de enlace compartido: abrir el enlace pegado.

## Licencia

MIT.
