# Dictado de voz (STT) nativo

Native Code transcribe voz en el propio equipo con **TinyASR**: modelos
Zipformer INT4 cuantizados (Apache-2.0), inferencia en CPU con SIMD (AVX2,
AVX-512, NEON), detección de voz Silero VAD (MIT), detección de idioma
`tinylid`, puntuación/mayúsculas, timestamps y detección de fin de turno. No
hay nube, ni audio que salga del ordenador, ni webview.

## Qué se ha integrado

| Pieza | Dónde |
| --- | --- |
| Catálogo de modelos fijado (tamaños y SHA-256) | `crates/native-code-core/src/stt/catalog.rs` |
| Descarga, verificación, descompresión, estado y borrado | `crates/native-code-core/src/stt/mod.rs` |
| Captura de micro (cpal), resampler 16 kHz, decodificador WAV | `crates/native-code-core/src/stt/audio.rs` |
| Reconocimiento en streaming + archivo completo, idioma automático | `crates/native-code-core/src/stt/mod.rs` |
| Controlador de dictado y estados del composer | `crates/native-code-gpui/src/dictation.rs` |
| Botón, indicador vivo y cancelación en el composer | `crates/native-code-gpui/src/conversation.rs` |
| Ajustes → Voice (interruptor, idioma, pack, modelos, atajo) | `crates/native-code-gpui/src/settings/pages/voice.rs` |
| Preferencias persistentes | `crates/native-code-gpui/src/settings/preferences.rs` |

Dependencias nuevas en `native-code-core`: `tinyasr` 0.1.0 (sin
dependencias, edición 2024) y `cpal` 0.18.2 (captura de audio multiplataforma).
Ninguna dependencia de GPUI entra en el núcleo.

## TinyASR: hechos verificados

- Librería Rust `tinyasr` 0.1.0 en crates.io, Apache-2.0, sin dependencias,
  `std`/`no_std`, con C API y WebAssembly. Versión de API/modelo **9**
  (`tinyasr::version() == 9`): un pase en streaming (Zipformer2 transducer),
  re-decode de contexto completo en pausas, Silero VAD integrado, cabeza de
  fin de turno (`eou_head`) y `tinypar` opcional para párrafos.
- Modelos: 38 packs de idiomas (~30–38 MiB comprimidos cada uno, 75 idiomas)
  más `silero_vad.onnx`, `tinylid.bin` (~4 MiB) y `tinypar.tpar`. El repositorio
  oficial es `TelegramMessenger/TinyASR` en Hugging Face; los pesos son
  Apache-2.0. Se entrenaron principalmente con **YODAS v3** (ESPnet,
  CC BY 3.0); la atribución por fuente está en la ficha del dataset.
- Entrada exacta: **mono `f32` a 16 000 Hz en `[-1, 1]`**
  (`tinyasr::SAMPLE_RATE`). La librería no acepta estéreo ni otras frecuencias.
- Calidad y rendimiento publicados por el proyecto (benchmark incluido en su
  README): inglés 7.8 WER/3.4 CER en FLEURS y 13.5/6.6 en Common Voice 17;
  español 5.7/2.0 y 8.9/3.3; ~65× tiempo real en un hilo en Apple M5 Pro y
  ~155× con 4 hilos en modo contexto completo (`beam=4`). RAM ~120 MiB con
  modelos cargados (más ~31 MiB si se carga `tinylid`).
- La API de crates.io 0.1.0 permite pasar una lista de idiomas por sesión
  (varios idiomas multiplican el coste de cada pase completo); aquí se fija un
  solo idioma por sesión y `tinylid` elige cuál antes de reconocer.

### Modelos por defecto y catálogo

- Pack por defecto: **`en-es-it-pt`** (inglés, español, italiano, portugués;
  32,2 MB comprimido, 35,2 MiB descomprimido). Cubre inglés y español con
  detección automática de idioma.
- Compartidos: `silero_vad.onnx` (1,9 MB), `tinylid.bin` (3,9 MB) y
  `tinypar.tpar` (0,7 MB). Descarga inicial total ≈ 38,7 MB (36,9 MiB);
  en disco ≈ 44,4 MB (42,3 MiB).
- El resto de packs (ruso/ucraniano, francés/alemán, chino, japonés, árabe…)
  están en el catálogo y se pueden descargar/borrar desde Ajustes → Voice.
- Todos los ficheros se descargan de la revisión fijada
  `0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239` de
  `TelegramMessenger/TinyASR`. Cada `.gz` se verifica contra su **SHA-256**
  (y tamaño cuando el catálogo lo conoce); después se descomprime en un
  temporal, se verifica el SHA-256 del fichero plano cuando está medido
  (pack por defecto, Silero, tinylid y tinypar) y se renombra atómicamente.
  Un checksum incorrecto no se instala y borra los temporales.
- Descargas con progreso y **hasta 3 intentos** ante errores de red; se pueden
  cancelar. Tras la descarga funciona sin conexión. Los modelos se pueden
  borrar por pack o todos a la vez; Ajustes muestra el tamaño en disco.

Ruta de datos: `<datos>/stt/models/` (`%LOCALAPPDATA%`, `Application Support`
o `XDG_DATA_HOME` según plataforma; `NATIVE_CODE_DATA_DIR` la aísla).

## Captura de audio

`cpal` usa la API nativa de cada escritorio:

- **Windows**: WASAPI (dispositivo de entrada por defecto).
- **macOS**: CoreAudio. `Info.plist` incluye `NSMicrophoneUsageDescription` y
  `assets/branding/Entitlements.plist` añade `com.apple.security.device.audio-input`
  para el runtime endurecido. macOS pide permiso la primera vez; si se deniega,
  el error lo explica y remite a Ajustes del Sistema → Privacidad y seguridad →
  Micrófono.
- **Linux**: ALSA (los plugins `pulse`/`pipewire` de ALSA enrutan a PulseAudio
  o PipeWire). Compilar requiere `libasound2-dev` (`alsa-sys`); está añadido a
  `scripts/linux/Dockerfile` y a `docs/INSTALL.md`.

El callback de audio se ejecuta en el hilo de audio del sistema y solo
convierte a mono `f32` y envía bloques por un canal. El hilo de trabajo
(`native-code-dictation`) remuestrea a 16 kHz con un **sinc con ventana
Blackman** y filtro antialias (`cutoff = min(1, 16000/entrada) * 0.94`),
alimenta `Session`/`Transcription` de TinyASR y publica eventos a la UI por
`async_channel`. La UI nunca bloquea: ni captura, ni carga de modelos, ni
inferencia ocurren en el hilo de GPUI.

Errores claros (`SttError`): permiso denegado (texto por sistema operativo),
sin dispositivo de entrada, formato no soportado, dispositivo desconectado,
modelos ausentes, descarga/checksum, carga de modelo o idioma no incluido.

### Detección de idioma

- Idioma explícito en Ajustes → Voice: se usa ese código (resuelto al código
  exacto del modelo; p. ej. `zh` → variante del pack).
- **Automático**: se graba y se acumula audio; a partir de ~1 s, y cada 0,75 s,
  `tinylid` (con Silero VAD) vota entre los idiomas del pack activo. Cuando la
  confianza ≥ 0,4 se crea la sesión en ese idioma y se le entrega todo el audio
  acumulado; a partir de ahí hay parciales en vivo. Si se para antes de
  detectar, se detecta sobre el clip completo y se transcribe en un pase de
  contexto completo. Sin `tinylid` o sin habla, se usa el idioma preferido
  (inglés si el pack lo tiene; si no, el primero del pack).

## UX del composer

- Botón de micrófono en la barra del composer, junto a adjuntar/enviar
  (`composer-dictation`), visible si Ajustes → Voice → Dictation está activo.
  Está también en el composer de los chats de Bot (mismo componente, estados,
  `Esc`, preferencia y atajo).
  Estados: micrófono (inactivo), cuadrado (grabando: un clic para), spinner
  (transcribiendo/descargando). Respeta `reduce-motion`, foco visible y
  `aria_label` por estado.
- Indicador vivo bajo los adjuntos (`composer-dictation-status`): «Opening
  microphone…», «Listening…» con el texto parcial en directo, «Transcribing on
  this PC…», descarga con porcentaje y barra, error con botón de descartar o
  «Retry dictation» al pulsar el micro.
- **Parar**: clic en el botón o automáticamente por silencio usando la cabeza
  de fin de turno de TinyASR con Silero VAD (además, tope de 120 s; si no hay
  habla durante >2,5 s antes de detectar idioma, termina vacío).
- **Cancelar**: `Esc` mientras se graba o transcribe, sin tocar el borrador.
- Al terminar, el texto final se **inserta en el composer en el cursor**
  (añade un espacio si hace falta; respeta el texto existente) y **no se
  envía**. Si el resultado está vacío muestra «No speech detected.».
- Descarga automática: si faltan modelos, el primer clic descarga lo necesario
  con progreso y, al terminar, empieza a grabar; un clic durante la descarga
  cancela.
- **Atajo**: `Ctrl+Alt+V` (`⌘⌥V` en macOS) alterna el dictado; se puede
  reasignar o desactivar en Ajustes → Keybindings (`Chat: Toggle Dictation`) y
  aparece también en Ajustes → Voice → Shortcut.
- Ajustes → Voice: interruptor de dictado, idioma (`Detect automatically` o
  idiomas del pack), pack activo con selector de todos los packs, instalar /
  borrar / borrar todo, tamaño de cada modelo y en disco, y el atajo. Todo se
  persiste en `Preferences` (`dictation`, `dictation_language`,
  `dictation_pack`, `keybindings`).

## API del núcleo (`native_code_core::stt`)

- `SttPaths::new(data_dir)`, `status(&paths)`, `missing_models(&paths, pack)`.
- `download_shared`, `download_pack`, `ensure_pack_ready(paths, pack, progress, cancel)`,
  `delete_pack`, `delete_shared`, `delete_all`.
- `start_dictation(DictationConfig) -> DictationHandle { events, control }`:
  eventos `Phase(Starting|Listening|Transcribing)`, `Partial(String)`,
  `Final { text, language }`, `Error(SttError)`; `control.stop()` / `cancel()`.
- `transcribe_audio(paths, pack, language, preferred, threads, &samples_16k)`
  y `transcribe_wav(...) -> TranscriptionResult { text, language, duration_s, elapsed_ms }`.
- `Resampler`, `resample_to_16k`, `decode_wav`, `load_wav_16k`, `words_text`,
  `resolve_language`, catálogo `PACKS` / `SHARED`.

## Pruebas y medidas

- Unitarias del núcleo (`stt::tests`): resampler 48k→16k (tono 1 kHz a 0,5 s,
  nivel y frecuencia preservados, tamaño correcto), rechazo de aliasing 12 kHz
  desde 44,1 kHz, passthrough 16k, decodificación WAV estéreo 48k + downmix +
  resample, unión de palabras/puntuación, resolución de variantes de idioma,
  descarga contra servidor HTTP local (checksum OK, checksum erróneo sin
  instalar ni dejar temporales, reintento tras 500, cancelación), estado y
  borrado, lista de modelos ausentes.
- Pruebas reales opcionales (`#[ignore]`): con `NATIVE_CODE_STT_TEST_DATA`
  (datos con `stt/models`) y `NATIVE_CODE_STT_TEST_WAV`:
  - `transcribe_wav_with_real_models` decodifica un WAV de voz y transcribe el
    archivo completo. En Windows con un WAV TTS de 16 bits/22,05 kHz de 5,18 s
    (frase inglesa) devolvió el texto exacto en **441–573 ms** desde el inicio
    de `transcribe_audio` (incluye carga de modelos, detección `tinylid` y pase
    completo; ~9–12× tiempo real).
  - `live_session_streams_partials_and_final_from_wav` alimenta el mismo
    `push_chunk` del worker en vivo por bloques de 100 ms: 12 parciales,
    `Eou` de fin de turno y el texto exacto en **1,61 s** de CPU para 5,18 s de
    audio (~3,2× tiempo real con re-decode continuo y parciales).
  - Pico de memoria del proceso en la prueba en vivo con idioma explícito:
    **98,5 MiB** (`PeakWorkingSet64`, sin `tinylid`; con detección automática
    se suma ~31 MiB).
  Ninguna de las dos es una prueba automática de `npm run check`.
- Pruebas GPUI: `dictation_tests` en `conversation.rs` renderizan estados
  (grabando/parcial/transcribiendo/descarga/error), comprueban el botón y el
  indicador, la inserción del texto final en el cursor sin enviar, el aviso sin
  habla y la cancelación con `Esc`; `conversation::bot::tests` cubre el composer
  de Bot; `dictation::tests` cubre la cara del botón por estado. Los tests de
  `Settings` cubren la página Voice.

### Límites conocidos

- El **micrófono físico** no se pudo probar en el entorno de desarrollo sin
  dispositivo/permiso interactivo; el pipeline se verificó con el WAV real y
  el código de captura compila para Windows y para Linux x64 (test de
  `native-code-core` en `ubuntu:20.04` con `libasound2-dev`); macOS no se
  compiló en este hilo. La prueba real de micrófono y permisos queda pendiente
  en cada escritorio.
- En Linux solo se enlaza ALSA; PulseAudio/PipeWire funcionan a través de su
  complemento ALSA. Wayland no cambia la captura (sí el foco global).
- La sesión de dictado en vivo reconoce un idioma a la vez; cambiar de idioma a
  mitad de frase no se detecta hasta la siguiente grabación.
- `tinylid` puede tardar en decidir con frases muy cortas (<1 s); en ese caso
  se usa el idioma preferido.
- La captura de audio no funciona en el host remoto ni en sandboxes sin
  dispositivo; la UI lo muestra como error del dispositivo.
- El binario `release` de Windows crece ~3,5 MiB respecto a la base
  (`v0.9.1`), por TinyASR + cpal (medido: 135.002.624 → 138.655.232 bytes,
  +3.652.608 bytes ≈ 3,5 MiB, en builds locales release de Windows).

## Licencias y atribución

- TinyASR (librería y modelos): Apache-2.0. Texto en
  [`docs/licenses/LICENSE-TINYASR-APACHE`](licenses/LICENSE-TINYASR-APACHE).
  Fuente: <https://github.com/dkaraush/tinyasr> y
  <https://huggingface.co/TelegramMessenger/TinyASR>.
- Silero VAD: MIT. Texto en
  [`docs/licenses/LICENSE-SILERO-VAD-MIT`](licenses/LICENSE-SILERO-VAD-MIT).
- Corpus de entrenamiento principal: YODAS v3 (ESPnet, CC BY 3.0); ver la
  ficha del dataset para la atribución por fuente.
- cpal: Apache-2.0.
- Resumen en [`NOTICE`](../NOTICE). Los empaquetadores de Windows, macOS y
  Linux copian las licencias nuevas junto al resto.

Ver también [`VERIFICATION.md`](VERIFICATION.md) y [`ARCHITECTURE.md`](ARCHITECTURE.md).
