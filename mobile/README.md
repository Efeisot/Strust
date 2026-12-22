# Strust Mobile

Flutter mobile/Linux client for **Strust**, modeled after the Strata web interface (`app/host/src` in `Efeisot/Strata`).

## Features

- **Android 16/17 Material 3 Expressive (AOSP)** — `dynamic_color` wallpaper theming (System / Dark / Light), segmented grouped list containers (`24dp` outer / `6dp` inner radius, zero 1px card borders), chunky gapped expressive sliders, thumb-icon switches, large AOSP editorial headers, and a floating capsule navigation bar.
- **Full Chat History Drawer** — Slide-out `NavigationDrawer` with search bar, date grouping (**Pinned**, **Today**, **Yesterday**, **Earlier**), pin/unpin, rename, Markdown export, and delete.
- **Vision / Image Upload** — Automatic vision detection from `/v1/models`, `/v1/info`, `/v1/telemetry`, and model name heuristics, plus a manual **Allow image uploads** override in Settings. Gallery/Camera picker on Android/iOS (`image_picker`), desktop file chooser fallback on Linux, thumbnail previews, and OpenAI-compatible `image_url` base64 streaming.
- **TR / EN Localization** — Switch cleanly between **Türkçe (TR)** and **English (EN)** in Settings (persisted locally).
- **Same-Network LAN Host Discovery** — Automatically finds Strust / Strata servers on your LAN via UDP beacon (`45678`/`45679`) plus bounded-concurrency HTTP `/v1/info` and `/v1/models` subnet probing.
- **QR Code Pairing (Camera + Paste)** — Live camera QR scanner (`mobile_scanner`) on Android/iOS with torch and camera switch, plus safe paste-fallback on desktop Linux.
- **Chat** — Multi-conversation switcher, streaming OpenAI-compatible SSE replies, stop/cancel generation, collapsible `Thinking` reasoning blocks, lightweight Markdown & fenced code block rendering with copy button, message copy/regenerate/delete, TTFT & decode `tok/s` metrics, inline model picker, context usage ring, and Markdown export.
- **Response Settings Sheet** — Per-response sampling controls mirroring Strata's `SamplingDrawer.tsx` (`Temperature`, `Top-p`, `Top-k`, `Repetition penalty`, `Max output tokens`, `Seed`, and `Show thinking blocks`).
- **Monitor & Speed** — Live `/v1/telemetry` polling (decode/prefill `tok/s`, slot occupancy, RAM usage, GPU/VRAM/expert residency card, topology summary, active slots), recent `/v1/activity` feed, auto-refresh toggle, and the interactive multi-user speed estimator with GPU duty-cycle slider.
- **Settings** — Grouped settings for TR/EN language, default system prompt, thinking display, sampling defaults, telemetry refresh interval, and local storage management.
- **Local Persistence** — Saves servers, conversations, language, sampling defaults, and refresh interval atomically via `path_provider` on Android/iOS and `~/.strust/mobile_state.json` on Linux.

## Development & Build

```bash
# Analyze & test
flutter analyze
flutter test

# Desktop Linux window (X11 / Xlibre)
flutter build linux --debug
./build/linux/x64/debug/bundle/strust_mobile

# Android debug APK (uses /opt/android-sdk)
flutter build apk --debug
# Output: build/app/outputs/flutter-apk/app-debug.apk
```
