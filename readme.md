# Fastube: cliente de YouTube nativo en Rust

Aplicación de escritorio para Windows 11, *local-first* y de uso personal. Sin motor web (Chromium/WebView2), sin telemetría propia y sin la API oficial de Google.

> Versiones y servicios comprobados el 2026-12-28 y 29. Lo que aún no está medido se marca como **por medir**.

---

## 1. Alcance

**Versión 1 (MVP):**
* Buscar vídeos, con paginación.
* Reproducirlos en una ventana de `mpv`, eligiendo calidad.
* Ver los vídeos de un canal y suscribirse en local.
* Historial, favoritos y ajustes guardados en el equipo.

**Fuera de la versión 1:** vídeo incrustado en la ventana de Fastube, descargas, comentarios, directos con chat, inicio de sesión y otros sistemas operativos.

### Objetivos medibles

| Objetivo | Meta | Cómo se mide |
| :--- | :--- | :--- |
| RAM de `fastube.exe` en reposo | `< 80 MB` (medido: 11 MB) | Administrador de tareas, compilación *release*. No incluye `mpv` ni Node, que son otros procesos |
| RAM de Node al consultar | Unos 85–95 MB durante 1–1,5 s (medido); 0 en reposo | El proceso se cierra al responder |
| RAM de `yt-dlp` en espera | Unos 40 MB (medido) | Hay uno desde que se muestran vídeos hasta cerrar Fastube |
| RAM tras cargar 100 resultados | `< 150 MB` (medido: 37 MB) | Igual, después de recorrer toda la lista |
| Fluidez | Sin tirones al desplazarse; la UI nunca espera a la red ni al disco | Prueba manual con 100 tarjetas |
| CPU en reposo | Cercana a 0 % (medido: 47 ms en 15 s, un 0,3 % de un núcleo) | Administrador de tareas |
| Arranque | Sin meta (medido: menos de 0,2 s) | La primera vez que se abre un `.exe` nuevo tarda 1–4 s, probablemente por el antivirus |

`iced` dibuja cuando algo cambia, así que no se persigue una tasa fija de FPS.

**Medido el 2026-12-29** con la ventana vacía, en *release* y en este equipo:

| Renderizador | RAM (Administrador de tareas) | CPU en 15 s de reposo |
| :--- | :--- | :--- |
| `wgpu` | 84,6 MB, por encima de la meta | 453 ms |
| `tiny-skia` (elegido) | 8,2 MB | 0 ms |

`tiny-skia` dibuja con la CPU. Al desplazar 114 tarjetas con miniaturas:

| Variante | ms por fotograma (mediana) |
| :--- | :--- |
| Sin ajustes | 49 |
| Repintando la ventana de una vez | 19 |
| Además, escalado rápido mientras se mueve (elegido) | 12,6 |

El primer ajuste está explicado en `ui/theme.rs` (`page`). Para repetir la medición:

```powershell
cargo run --release --features medir -- medir
cargo run --release --features medir -- medir historial
cargo run --release --features medir -- medir novedades
```

---

## 2. Requisitos del equipo

| Herramienta | Estado en este equipo | Para qué |
| :--- | :--- | :--- |
| Rust estable (MSVC) | Instalado, 1.100.1 | Compilar (`iced` 0.14 pide 1.88 o superior) |
| Visual Studio Build Tools (C++) | Instalado | Enlazador de Windows |
| Node | Instalado, 26.15.1 | Ejecutar el extractor (YouTube.js) y servir de motor JavaScript a `yt-dlp` (mínimo 22) |
| `mpv` | Instalado, 0.42.0 | Reproducir |
| `yt-dlp` | Instalado, 2026.12.12 | Obtener los streams para `mpv` |

```powershell
winget install --id mpv-player.mpv -e
```

```powershell
winget install --id yt-dlp.yt-dlp -e --skip-dependencies
```

`mpv-player.mpv` es el paquete oficial; `shinchiro.mpv` se descarga del repositorio de un tercero. `--skip-dependencies` evita instalar Deno y FFmpeg, que no hacen falta para reproducir.

`yt-dlp` solo activa Deno por defecto. Para usar el Node ya instalado, Fastube le pasará `js-runtimes=node`. Node es obligatorio: sin él no hay búsqueda ni reproducción.

---

## 3. Stack

| Capa | Crate / herramienta | Notas |
| :--- | :--- | :--- |
| Interfaz | `iced` 0.14 | Renderizador por software `tiny-skia`, sin `wgpu`. Feature `image-without-codecs` (las miniaturas las decodifica el crate `image`). `svg` se añade solo si hay iconos SVG |
| Asincronía | `tokio` 1 | Solo las features necesarias, no `full`. `iced` arranca el runtime; no se usa `#[tokio::main]` |
| Datos de YouTube | YouTube.js (`youtubei.js` 18.3.0) sobre Node | Proceso que se abre al consultar y se cierra al responder. Versión fijada exacta |
| Empaquetado del extractor | `esbuild` | Solo en desarrollo. Une el extractor y YouTube.js en un archivo de 1,3 MB |
| HTTP (miniaturas) | `reqwest` 0.13 | Con `rustls`, solo para descargar miniaturas |
| Imágenes | `image` 0.25 | Decodificar y reducir las miniaturas antes de pasarlas a `iced` |
| Caché en memoria | `lru` 0.19 | Límite fijo de miniaturas |
| Reproductor | `mpv` + `yt-dlp` | Procesos externos. `mpv` se controla por named pipe |
| Persistencia | `serde`, `serde_json` | JSON con escritura atómica |
| Rutas | `directories` 6 | Datos en `%APPDATA%`, caché en `%LOCALAPPDATA%` |
| Icono y manifiesto | `winresource` 0.1 | Dependencia de compilación |

### `Cargo.toml` completo

Cada dependencia se añade en la fase que la necesita; la fase 0 solo usa `iced`.

```toml
[package]
name = "fastube"
version = "1.0.0"
edition = "2024"
rust-version = "1.88"

[features]
# Añade `fastube medir`, que mide la fluidez y la RAM.
medir = []

[dependencies]
iced = { version = "0.14", default-features = false, features = ["tiny-skia", "crisp", "web-colors", "tokio", "image-without-codecs"] }
tokio = { version = "1", features = ["io-util", "macros", "net", "process", "rt", "sync", "time"] }
reqwest = { version = "0.13", default-features = false, features = ["rustls"] }
image = { version = "0.25", default-features = false, features = ["jpeg", "webp"] }
lru = "0.19"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
directories = "6"

[build-dependencies]
winresource = "0.1"

[dev-dependencies]
iced_test = "0.14"

[profile.release]
lto = "thin"
codegen-units = 1
strip = true
```

---

## 4. Extractor: YouTube.js

### Qué se ha probado

| Función | Resultado |
| :--- | :--- |
| Búsqueda | 20 vídeos con título, duración, canal, vistas, fecha y miniaturas |
| «Cargar más» | Funciona en un proceso nuevo, pasando solo el token de continuación |
| Vídeos de un canal | 3 canales, 30 vídeos cada uno, todos con fecha y duración |
| Sugerencias | Funciona |
| Un solo archivo `.mjs` | Funciona sin instalar paquetes en el equipo de destino |
| Tiempo por consulta | 1–1,3 s, con el arranque de Node incluido |

Se descartó `rustypipe`: su última versión es de abril de 2025 y los 90 vídeos de canal probados llegaron sin duración ni fecha. El RSS de canales tampoco se usa: YouTube devolvió error 503.

### Cómo se comunica con Fastube

1. Fastube abre `node extractor.mjs`, sin ventana de consola.
2. Escribe **una petición JSON** en la entrada estándar y la cierra.
3. El extractor responde con **una línea JSON por resultado** en la salida estándar y termina.
4. Los avisos van solo a la salida de errores; Fastube los guarda para diagnóstico.

```json
{"v":1,"op":"search","query":"rust programming"}
{"v":1,"op":"search_more","token":"..."}
{"v":1,"op":"suggest","query":"rust prog"}
{"v":1,"op":"channel","ids":["UCsBjURrPoezykLs9EqgamOA"]}
{"v":1,"op":"channel_more","token":"..."}
```

```json
{"ok":true,"videos":[],"next":"..."}
{"ok":true,"suggestions":["rust programming"]}
{"ok":true,"id":"UCsBjURrPoezykLs9EqgamOA","videos":[],"next":null}
{"ok":false,"id":"UCaaaaaaaaaaaaaaaaaaaaaa","error":{"kind":"not_found","message":"..."}}
```

`kind` puede ser `network`, `not_found`, `blocked`, `old_node`, `bad_request` o `parse`. Cada vídeo lleva `id`, `title`, `channel_id`, `channel_name`, `duration_s`, `published_text`, `views_text` y `thumbnail`; todos menos `id` y `title` pueden faltar.

### Reglas

* `channel` responde con una línea por canal, según llegan. Un error con `id` es solo de ese canal; sin `id`, de toda la consulta.
* Tiempo máximo de 15 s por línea de respuesta. Si se corta a medias, se aprovechan los canales que ya llegaron. Al vencer, o si el usuario lanza otra búsqueda, se mata el proceso.
* Las novedades de varios canales van en **un solo proceso**, con 4 canales a la vez, para no abrir un Node por canal.
* `Innertube.create` usa `retrieve_player: false`, porque los streams los obtiene `yt-dlp`, y `retrieve_innertube_config: false`, que ahorra cerca de 1 s sin perder región ni idioma.
* El idioma se fija en inglés (`lang: "en"`) para interpretar siempre igual textos como `6d ago`. La interfaz los traduce.
* Los vídeos de un canal salen de una sola petición a su pestaña «Vídeos». Ahí YouTube usa otro formato, sin el canal y con las vistas abreviadas (`2.7M`).
* YouTube solo da fechas relativas. Se convierten a una fecha aproximada, suficiente para ordenar las novedades.
* YouTube.js a veces avisa de elementos que no reconoce y aun así responde bien. Un aviso no es un error.
* El archivo empaquetado se guarda en el repositorio y se incrusta en `fastube.exe`. Al arrancar se copia a `%LOCALAPPDATA%\Fastube\` si falta o ha cambiado.

**Riesgo principal:** YouTube puede cambiar su API interna y romper el extractor. Se arregla actualizando `youtubei.js`, volviendo a empaquetar y pasando las pruebas de red. Solo `extractor/` conoce YouTube.js, así que también se puede sustituir.

**Licencia:** YouTube.js es MIT, sin las obligaciones GPL que traía `rustypipe`.

---

## 5. Estructura del código

```text
Fastube/
├── Cargo.toml
├── build.rs                 # Icono y manifiesto de Windows
├── readme.md
├── extractor/
│   ├── package.json         # youtubei.js y esbuild con versión exacta
│   ├── package-lock.json
│   ├── src/                 # Lee la petición y responde en JSON
│   ├── test/                # Pruebas unitarias y de red
│   └── dist/extractor.mjs   # Empaquetado; se guarda en el repositorio
├── assets/
│   ├── icon.ps1             # Dibuja los dos iconos
│   ├── icon.ico             # Para el .exe
│   ├── icon.rgba            # Para la ventana
│   └── fastube.manifest     # Nitidez en pantallas con escala y rutas largas
└── src/
    ├── main.rs              # Ventana y arranque de iced
    ├── app.rs               # State, Message, update, view, subscription
    ├── app/news.rs         # Mezcla y caché de las novedades
    ├── app/medir.rs         # Medición de fluidez y RAM (feature `medir`)
    ├── models.rs            # Video, Channel, Config (sin formatos de YouTube.js)
    ├── error.rs             # Errores con mensaje legible para el usuario
    ├── services/
    │   ├── mod.rs
    │   ├── tools.rs         # Localiza Node, mpv y yt-dlp
    │   ├── youtube.rs       # Lanza Node y traduce sus respuestas
    │   ├── thumbnails.rs    # Descarga, reducción y caché
    │   ├── resolver.rs      # Direcciones de los vídeos con yt-dlp ya arrancado
    │   └── player.rs        # Lanzar mpv y controlarlo por IPC
    ├── storage/
    │   ├── mod.rs
    │   └── repository.rs    # JSON con escritura atómica
    └── ui/
        ├── mod.rs
        ├── theme.rs
        ├── settings.rs      # Calidad y rutas de los programas
        ├── sidebar.rs
        ├── suggestions.rs
        ├── video_grid.rs    # Rejilla que solo construye las tarjetas a la vista
        ├── video_card.rs
        └── player_bar.rs    # Título actual, pausa, calidad y cola
```

Los archivos se crean en la fase que los necesita, no todos al principio.

---

## 6. Decisiones de diseño

**Interfaz**
* `update` nunca bloquea: red, disco y procesos van en `Task`.
* Cada búsqueda lleva un número. Si llega la respuesta de una búsqueda anterior, se descarta.
* Toda pantalla con datos tiene cuatro estados: cargando, con datos, vacía y error con botón de reintentar.

**Miniaturas**
* Se descargan como máximo 6 a la vez y se reducen al tamaño de la tarjeta.
* Solo se cargan las de las tarjetas a la vista o cercanas; si salen de la vista, se cancelan.
* Memoria: LRU de 100 imágenes. Disco: máximo 200 MB; al arrancar se borran las más antiguas.
* Solo se aceptan de `ytimg.com` por HTTPS y de hasta 2 MB.
* Las tarjetas no usan `clip`: cada recorte es una capa más que `tiny-skia` repasa.

**Reproductor**
* `mpv` se abre en su propia ventana; Fastube la controla con `--input-ipc-server=\\.\pipe\fastube-<pid>-<n>`, con un mensaje JSON por línea.
* Una sola instancia de `mpv`, abierta con `--idle=yes`. Elegir otro vídeo se lo envía con `loadfile`; al acabar el último de la cola se cierra.
* `mpv` numera cada `loadfile`. Con ese número se ignoran los avisos atrasados del vídeo anterior.
* La cola la lleva Fastube, no `mpv`. Dura hasta cerrar Fastube, y si un vídeo falla se para para no gastarla entera.
* Vía rápida (`resolver.rs`): `yt-dlp.exe` tarda unos 4 s solo en arrancar, así que Fastube tiene uno abierto que espera la dirección por su entrada estándar. Se abre al haber vídeos a la vista y ocupa unos 40 MB. Mientras se ve un vídeo se consulta ya el siguiente de la cola.
* La vía rápida usa el cliente `visionos` de `yt-dlp`, que evita los acertijos de JavaScript y la espera de 4 s. YouTube limita al azar parte de sus direcciones (6 de 24 en la prueba): solo dejan bajar el principio. Por eso se pide antes el último byte de cada archivo y, si se rechaza, se consulta de nuevo, hasta 3 veces.
* Vía lenta: `mpv` llama a `yt-dlp` por su cuenta, como en la fase 1. Se usa con los directos y siempre que la rápida falla, aunque sea a mitad del vídeo.
* Al cerrar Fastube se cierra `mpv`.
* El inicio se detecta con el aviso `playback-restart`, y el motivo de un fallo llega por el mismo canal con `request_log_messages`.
* Argumentos base: `--hwdec=auto-safe`, `--force-window=immediate`, `--ytdl-raw-options=js-runtimes=node`.
* Calidad mediante la opción `ytdl-format` de cada `loadfile`, por ejemplo `bv*[height<=1080]+ba/b[height<=1080]`. Cambiarla vuelve a abrir el vídeo por donde iba. Se guarda en `config.json`.
* Los argumentos se pasan por separado con `Command`, sin shell, y la URL se construye a partir de un ID validado.
* Si falta `mpv`, `yt-dlp` o Node 22 o superior, se muestra un aviso con el comando de instalación. Ajustes permite indicar sus rutas.
* La ruta elegida tiene que acabar en `mpv.exe`, `yt-dlp.exe` o `node.exe`; también vale la carpeta. Si deja de existir, se vuelve a buscar el programa y Ajustes lo avisa.

**Datos**
* `%APPDATA%\Fastube\`: `config.json`, `history.json`, `favorites.json`, `subscriptions.json`.
* `%LOCALAPPDATA%\Fastube\`: miniaturas y el extractor copiado desde `fastube.exe`.
* Con la variable `FASTUBE_DATA_DIR` se usa otra carpeta de datos, útil para hacer pruebas.
* Cada JSON lleva `version` para poder migrarlo. Se escribe en un temporal de la misma carpeta, se espera a que esté en el disco y luego se reemplaza.
* Se guarda en otro hilo tras cada cambio, y al cerrar se guarda lo que falte.
* Si un JSON está dañado, se copia a `.bak`, se conserva lo que se entienda y se avisa; nunca se sobrescribe sin copia. Si no se puede leer o copiar, no se escribe nada en él.
* El historial y los favoritos guardan como máximo 5.000 entradas cada uno, y las suscripciones, 1.000. Un vídeo entra en el historial cuando empieza a reproducirse.
* No se guardan las vistas ni la antigüedad del vídeo, porque se quedarían anticuadas.

**Privacidad**
* No hay cuenta ni telemetría, pero YouTube sigue viendo la IP y las peticiones. Las suscripciones y el historial no salen del equipo.

---

## 7. Fases

Cada fase termina con la aplicación funcionando. No se empieza la siguiente sin cumplir «Hecho cuando».

### Fase 0: Base
- [x] Instalar `mpv` y `yt-dlp`; comprobar a mano que `mpv` reproduce un vídeo de YouTube con Node.
- [x] `git init`, `.gitignore` (con `target/` y `node_modules/`) y proyecto `cargo`.
- [x] Ventana de `iced` con un texto; medir la RAM en *release*.

**Hecho cuando:** la ventana abre, `mpv` reproduce una URL y hay una cifra real de RAM.

### Fase 1: Buscar y reproducir
- [x] Mostrar «Abriendo vídeo…» desde el clic: la primera imagen tardó 13,5 s en la prueba (8 s de `yt-dlp` y 4 s de espera que pide YouTube).
- [x] `extractor/` con la operación `search` y su empaquetado.
- [x] `models.rs`, `error.rs` y `services/youtube.rs`, que lanza el extractor.
- [x] Campo de búsqueda y lista de resultados en texto.
- [x] `services/player.rs`: abrir el vídeo elegido en `mpv`.

**Hecho cuando:** se busca, se hace clic y el vídeo se reproduce; sin internet o sin Node aparece un error claro, y no quedan procesos de Node abiertos.

**Comprobado el 2026-12-29:** resultados en 1–2 s, reproducción unos 14 s después del clic y 9,5 MB de RAM con 20 resultados en texto.

### Fase 2: Tarjetas y miniaturas
- [x] `video_card.rs`, `theme.rs` y `thumbnails.rs` con caché.
- [x] Operación `search_more` y botón «Cargar más».
- [x] Operación `suggest` y sugerencias al escribir, con una pausa de 300 ms antes de consultar.

**Hecho cuando:** 100 resultados se recorren sin tirones y se cumple la meta de RAM. Si `tiny-skia` no va fluido con miniaturas, se vuelve a `wgpu` y se revisa la meta.

**Comprobado el 2026-12-29:** 114 vídeos, 12,6 ms por fotograma en movimiento (unos 79 FPS) y 46 MB de RAM.

### Fase 3: Datos locales
- [x] `repository.rs`, historial, favoritos y barra lateral.

**Hecho cuando:** los datos sobreviven a cerrar la aplicación y un JSON dañado no la rompe.

**Comprobado el 2026-12-29:** ambas cosas. Con 5.000 vídeos en el historial la lista va igual que con 100: 11,6 ms por fotograma y 39 MB de RAM.

### Fase 4: Canales y suscripciones
- [x] Operación `channel`, página de canal y suscripción local.
- [x] Novedades: un solo proceso para todos los canales y caché de 15 minutos.

**Hecho cuando:** las novedades cargan aunque falle uno de los canales.

**Comprobado el 2026-12-29:** 73 canales, uno de ellos inexistente, en 5,4 s. Con los 2.007 vídeos que devuelven, 11,8 ms por fotograma y 54 MB de RAM.

* La caché de novedades está en memoria: al abrir Fastube se vuelven a pedir.
* Un canal que falla conserva los vídeos que ya se tenían de él.

### Fase 5: Control del reproductor
- [x] IPC con `mpv`: pausa, progreso, cola y calidad.
- [x] `player_bar.rs`.

**Hecho cuando:** la barra refleja el estado real de `mpv` y cerrarlo a mano no deja la aplicación colgada.

**Comprobado el 2026-12-29:** ambas cosas, con vídeos reales. `mpv` abre su canal en unos 0,3 s y sigue siendo el mismo proceso al cambiar de vídeo.

**Arranque de los vídeos, 2026-12-29:** de 12–13 s a unos 3–5 s, y menos de 0,5 s si es el siguiente de la cola. Cerca de uno de cada cuatro necesita repetir la consulta y tarda unos 3 s más por intento.

### Fase 6: Cierre
- [x] Ajustes (rutas y calidad), icono, manifiesto y compilación *release* sin consola.
- [x] Repetir las mediciones de la sección 1.

**Hecho cuando:** `fastube.exe` se abre con doble clic y cumple los objetivos.

**Comprobado el 2026-12-29** con la versión 1.0.0 (11,8 MB): se abre sin consola y cumple todos los objetivos.

| Lista | ms por fotograma en movimiento | RAM |
| :--- | :--- | :--- |
| 110 resultados | 11,0 | 37 MB |
| 5.000 vídeos en el historial | 13,6 | 40 MB |
| 2.283 novedades de 80 canales | 13,0 | 55 MB |

Para crear el ejecutable, que queda en `target\release\fastube.exe` y se puede copiar a cualquier carpeta:

```powershell
cargo build --release
```

### Pruebas
* Unitarias: lectura de respuestas del extractor (incluidas incompletas o dañadas), fechas relativas, validación de IDs, mensajes de `mpv`, lectura y escritura de JSON.
* De red: marcadas con `#[ignore]` y ejecutadas aparte, para detectar si YouTube ha cambiado.
* Completa: `iced_test` maneja la aplicación real (escribe, pulsa y reproduce) y comprueba que no quedan procesos.
* En cada fase: `cargo fmt --check`, `cargo clippy -- -D warnings` y `cargo test`.

```powershell
cargo test
```

Con las de red, que además abren `mpv` con sonido:

```powershell
cargo test -- --include-ignored
```

Tras cambiar `extractor/src/` hay que volver a empaquetar (la primera vez, con `npm install` antes):

```powershell
npm run build --prefix extractor
```
