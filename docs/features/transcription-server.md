# Local transcription server

Open **Settings → Transcription** and turn on **Share local transcription with other apps**. Use the displayed Base URL and copy the token into the client app. The default base URL is `http://127.0.0.1:8178/v1`. Use `127.0.0.1` when configuring clients so a client that resolves IPv6 first reaches the right listener.

Clients send `Authorization: Bearer <token>` on both endpoints.

- `GET /v1/models` lists `parakeet-ultra`.
- `POST /v1/audio/transcriptions` accepts a multipart form with a nonempty `file`. It accepts the optional `model` field for client compatibility and always uses Parakeet Ultra. An optional `language` is validated and Parakeet detects the language itself. Choose `response_format=json` for `{"text":"…"}` or `response_format=text` for plain UTF-8. JSON is the default.

## Invariants

- Sharing is off by default. The listener binds only IPv4 loopback, on a port from 1024 through 65535. Disable sharing, change the port, or quit to close the old listener and cancel its requests.
- Only the local preference file can enable sharing at startup. Backups exclude that file and the token. A backup restore leaves existing local preferences in place.
- The 32-byte random token lives in the Keychain. The UI copies it with the concealed and current-host-only pasteboard options. Regeneration replaces the active token after saving it successfully. Each request reads the current token when its complete header is validated, including on a socket accepted before rotation. A failed write leaves the current token usable.
- Each connection serves one request, with no more than eight clients at once. Missing or foreign Host headers are refused before checking the bearer token. The 16 KiB head has five seconds to arrive. The full request has 30 seconds. Uploads require Content-Length and allow 25 MiB of audio plus 64 KiB of form overhead. `Expect: 100-continue` receives an interim reply after header validation.
- The upload must start with a recognized WAV, FLAC, Ogg, MP3, MP4/M4A, or WebM signature. The system decoder must also support the container and codec on this Mac. Audio over one hour is refused. Uploads are staged in private temporary files for decoding and removed when work ends. Startup sweeps this app's stale uploads.
- Validated uploads reach one model worker in submission order. In the native app, the host's speech coordinator grants one lease across HTTP, Dictation and downloads. Dictation can cancel the active HTTP lease and keeps accepted uploads in queue order. A full queue or a model in use by Dictation or downloads returns 503 with `Retry-After: 5`. The GPUI app uses the `SpeechUse` gate. The host installs the pinned model on demand and streams decoded PCM to the granted worker in bounded frames. Only the worker loads the model and runs inference. Recognition uses bounded batches of mono 16 kHz samples and stays on this Mac.
- While sharing is off, the page keeps the port, address and token controls, dimmed and taking no click or key (`form::gated`). If the listener dies while sharing is on, the server stops and the page drops "Listening on this Mac only" and says sharing stopped.
- The listener and model worker block when idle. Each upload can half-close its sending side and still read the reply. A reset cancels pending or active work, including during decode. Disabling sharing signals cancellation and closes active sockets. The coordinator retains the grant until a terminal reply or reaped worker death.

## Source and differences

The source is the AGPL-3.0-or-later Tinycast fork at `fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b`. Paths below are relative to that source tree.

| Source | Behaviour carried over |
| --- | --- |
| `docs/features/dictation.md:115–140` | Routes, loopback binding, opt-in, backup exclusion, authentication, limits, queue and cleanup |
| `Tinycast/Features/DictationSharing/Model/DictationServerClients.swift:3–47` | Client cap and cancellation through the reply |
| `Tinycast/Features/DictationSharing/Model/DictationServerHTTP.swift:4–140` and `:142–217` | Head validation, routing, deadlines, token and response shapes |
| `Tinycast/Features/DictationSharing/Model/DictationServerQueue.swift:3–57` | Bounded FIFO access to the model |
| `Tinycast/Features/DictationSharing/Model/DictationServerUpload.swift:7–130` and `:133–189` | Multipart fields, signatures, duration, staging cleanup and the one-request reader |
| `Tinycast/Features/DictationSharing/Service/DictationServer.swift:16–138`, `:140–219` and `:222–285` | Preferences, Keychain, listener lifecycle, decoding and speech dispatch |
| `Tinycast/Features/DictationSharing/Service/DictationServerListener.swift:4–58` | IPv4-only listener, request reads, half-close and reset handling |
| `Tinycast/Features/DictationSharing/Settings/DictationSharingSection.swift:15–99` | Switch, port, address, token controls, confirmation and status |

- Islandcast has a standalone Settings page because microphone Dictation has yet to be ported. A local JSON file replaces the fork's defaults suite. GPUI commits a port on Apply or Return and offers Copy URL. The token buttons require a listening server.
- `ManagedParakeet` and `SpeechUse` replace the add-on runner and Dictation coordinator. The server always lists Parakeet Ultra with `owned_by: islandcast` and accepts the language field for compatibility. If foreground or download speech owns the gate, a request receives 503 instead of waiting for microphone state. The shared model installer runs on demand. Sharing errors appear in the HTTP reply, and the Settings page reports listener status.
- A blocking TCP listener follows Islandcast IPC. Blocking socket reads and macOS kernel notifications replace the source's Network framework tasks and deadline sleeps. The system Extended Audio File API reads the private temporary upload and converts to mono 16 kHz in bounded batches. Format availability follows the macOS codecs installed on the host.
- Ambiguous duplicate upload files and headers, malformed boundary framing, and methods or paths outside the two routes are refused. The parser accepts HTTP/1.0 and HTTP/1.1 explicitly, treats a boundary prefix inside binary data as audio, and uses Islandcast's name in responses.

## Validation

Core tests cover byte-by-byte reads, authentication and routing, multipart validation and limits, both response formats, FIFO and speech arbitration, connection tracking, local preferences and backup exclusion. macOS tests cover loopback binding, a complete upload with a half-close, reset during decode, cancellation on disable, token rotation, the request deadline and the upload sweep. Headless facade tests run the real worker protocol with a fake model to check bounded FIFO order and cancellation. `settings::switches_off` walks the sharing switch. A real-model check uses an installed Parakeet Ultra model and a local audio fixture from a client on the same Mac.
