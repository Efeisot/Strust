# Strust Mobile

Flutter mobile client for **Strust**, modeled after the Strata web interface (`app/host/src` in `Efeisot/Strata`).

## Features

- **Chat** — Multi-conversation switcher, streaming OpenAI-compatible SSE replies, stop/cancel generation, collapsible `Thinking` reasoning blocks, lightweight Markdown & fenced code block rendering with copy button, message copy/regenerate/delete, TTFT & decode `tok/s` metrics, inline model picker, and context token estimate.
- **Response Settings Sheet** — Per-response sampling controls mirroring Strata's `SamplingDrawer.tsx` (`Temperature`, `Top-p`, `Top-k`, `Repetition penalty`, `Max output tokens`, `Seed`, and `Show thinking blocks`).
- **Connect & Models** — Paste JSON or URL payloads from `strata qr`, manual URL/API key config, latency & `/v1/telemetry` capability probe, saved servers list with quick switch, and served model selector from `/v1/models`.
- **Monitor & Speed** — Live `/v1/telemetry` polling (decode/prefill `tok/s`, slot occupancy, RAM usage, topology summary, active slots), recent `/v1/activity` feed, auto-refresh toggle, and the interactive multi-user speed estimator with GPU duty-cycle slider.
- **Settings** — Grouped settings for default system prompt, thinking display, sampling defaults, telemetry refresh interval, and local storage management.
- **Local Persistence** — Saves servers, conversations, sampling defaults, and refresh interval atomically to `~/.strust/mobile_state.json`.

## Development

```bash
flutter analyze
flutter test
```
