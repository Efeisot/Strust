# The Rust command line

The `strust` command (also installed as the `strata` binary alias) is a 100% Python-free native
Rust CLI under `Strust/cli`. All core user commands—interactive launcher, streaming chat, server
serving, model discovery, downloads, telemetry status, live monitor, and activity logs—run
natively with zero Python dependency.

## What is native today

| Command | Status |
| --- | --- |
| `strust` / `strust launch [MODEL]` | Native: interactive TUI launcher that discovers local GGUF models, DSpark drafters, and LoRA adapters, plus non-interactive quick launch (`--quick`/`--auto`, `--model`, `--draft`, `--lora`, `--qr`/`--no-qr`, `--dry-run`). |
| `strust chat [OPTIONS]` | Native: streaming SSE terminal chat client for any OpenAI / Strust server (`--url`, `--model`, `--api-key`, `--system`, `--temp`, `--max-tokens`, `--prompt`). |
| `strust --version` / `-V` | Native: prints `strust / strata <version> (build <build>; native rust)`. |
| `strust --help` / `-h` / `help` | Native: prints complete CLI usage and command overview. |
| `strust --native-status` | Native: lists native commands, optional app folder, and optional Python interpreter. |
| `strust status [--url URL] [--json]` | Native: defaults to `http://127.0.0.1:8080` when no URL/connection/env is set; renders a clean ANSI table (status, model ID, vision support, GPU VRAM/experts, throughput, slots, RAM, totals) or sanitized v1 JSON (`--json`). Falls back to `/v1/models` if `/v1/telemetry` returns 404. |
| `strust models [list] [--served\|--installed] [--json]` | Native: lists local installed GGUF/LoRA inventory by default (`--installed` / `--install-dir`), or queries the served model with `--served` from `/v1/telemetry` (with `/v1/models` fallback for human output). |
| `strust monitor [--url URL] [--once] [--interval S] [--json]` | Native: defaults to `http://127.0.0.1:8080`; live-refreshing 1s ANSI monitor (exits cleanly on Ctrl-C), single snapshot with `--once`, or v1 JSON snapshot with `--once --json`. |
| `strust logs [--url URL] [--follow] [--interval S] [--json]` | Native: defaults to `http://127.0.0.1:8080`; renders recent activity/events from `/v1/activity` (with `/v1/telemetry` fallback), supports `--follow` polling (human or `--output jsonl`), and one-shot `--json`. |
| `strust hub list\|files\|download\|use` | Native: Hugging Face browser and resumable, size- and SHA-256-checked downloader. |
| `strust downloads [list\|get\|loras]` | Native: curated catalog of models, drafters, and harness LoRA adapters (`--category`, `--family`, `--local`, `--json`), local `models/` + `$STRATA_HUB_DIR` inventory (including PEFT `adapter_config.json` metadata), and `get <id-or-repo>` delegating to `hub download` with SHA-256 verification. |
| `strust serve --model PATH [--model-path PATH] [--qr]` | Native: launches `engines/strata-minicpm5` with `--vram-mib` / `--vram-reserve-mib` / `--gpu-usage-limit`, repeatable `--lora PATH[:SCALE]` (or `--lora auto`), drafter flags (`--draft`/`--draft-model`, `--draft-window`, `--draft-conf`), optional `--api-key`, UDP LAN discovery beacon (`45678`/`45679`), and optional terminal `--qr` pairing. |
| `strust connect [qr\|list]` / `strust qr` | Native: mobile QR pairing and app/harness table in human and `--output json` forms. |
| `strust families [NAME] [--json]` | Native: prints model family metadata (`minicpm5`, `glimmer`, `qwen4`, `nemochonk`). |
| `strust estimate [--family NAME \| --preset NAME]` | Native: estimates single- and multi-user decode throughput using hardware or model-family presets. |
| `strust update --check [--feed URL_OR_PATH]` | Native: read-only feed check comparing installed versions against `strata-feed.json`. |
| `strust connection list\|show\|create\|set` | Native on POSIX: reads and edits owner-only connection records with validation and revisioning. |
| `strust config show` | Native on POSIX: resolves URL, connection, credential reference, timeout and their origins. |
| `strust presets list\|show\|apply\|rename\|delete\|undo\|export` | Native on POSIX: reads and edits saved tuning presets with history and atomic writes. |
| `strust complete --shell bash\|zsh\|fish` | Native: generated from the checked-in CLI grammar (`grammar.json`). |
| `strust install [setup.py options]` | Native in a source checkout: passes setup arguments to `setup.py`. |
| `strust topo` | Native when `--exe`, `$STRATA_TOPO_EXE`, or a source checkout provides `strata-topo`. |

Set `STRATA_CLI_TRACE=1` to see whether an optional Python fallback path was invoked;
`STRATA_CLI_PYTHON=off` refuses any Python fallback. When `strata.py` is absent (standalone
Strust installation), all core commands above continue to work with zero Python dependency.

## Build and run

```sh
cd Strust/cli
cargo build --release
./target/release/strust --version
./target/release/strust --native-status
./target/release/strust launch --quick --dry-run
./target/release/strust models
./target/release/strust status
./target/release/strust monitor --once
./target/release/strust logs
./target/release/strust chat
```

Both `target/release/strust` and `target/release/strata` are built from the same crate and can be
installed to `~/.local/bin/strust` and `~/.local/bin/strata`.

## Browse models and harness adapters

The native `hub` command is the CLI window onto Hugging Face for models that are not in Strata's
built-in catalogue:

```sh
strata hub list --org openbmb --gguf
strata hub list --org AtomicChat --gguf --tag harness-adapter
strata hub list --tag harness-adapter --tag pi
strata hub list --tag abliterated --search MiniCPM5
strata hub files openbmb/MiniCPM5-15B-A2.5B-GGUF
strata hub download openbmb/MiniCPM5-15B-A2.5B-GGUF --file '*Q4_K_M.gguf'
strata hub download harness-hub/Inkling-2-Mini-pi-adapted-GGUF --merged --file '*Q8_0.gguf'
strata hub use strata-hub/MiniCPM5-15B-A2.5B-GGUF
```

`hub list` filters by repository owner (`--org`, repeated), tags (`--tag`, repeated), a search
string, GGUF files (`--gguf`) and the abliterated tag (`--abliterated`). `hub files` shows every
file's size and LFS SHA-256. `hub download` selects every `.gguf` plus a LoRA adapter stored beside
it; a repository without GGUFs selects its safetensors/config/tokenizer files. `--file GLOB` can be
repeated and matches the repository path or the file name. Files are written beside a `.part` while
they come, resumed on the next run, and checked against the Hub's size and SHA-256. `--dry-run`
shows the plan without writing, and `--json` gives the machine-readable answer.

`hub use PATH` hands the folder or file to `strata launch --model-path PATH`. That launch checks
the architecture and the engine as it always does; a model the engine cannot run is refused there
with the same sentence it always used. Listing and downloading a model never claims engine support.
Harness adapters are PEFT/LoRA repositories or their merged GGUF releases: a merged GGUF is an
ordinary model file for the launch path; a LoRA repository is fetched for a runtime that can apply
it (keep the `adapter/` files and the adapter config next to the model).

## Migration contract

A command is ported when it is listed in `NATIVE` in `terminal/crates/strata-cli/src/main.rs` and
the Rust code handles its whole grammar. Each port follows these rules:

1. **Same contract.** The same arguments, exit codes, standard output and standard error for the
   same inputs. Python's exit codes are part of the interface: 0 success, 2 usage/refusal, 5 a
   component that is not installed, 6 a file/OS failure. Tests for the Python path are the
   acceptance tests for the Rust path.
2. **Native first, fallback exact.** A command that cannot parse an argument it does not know yet
   must fall back before doing anything, never print a partial native result. The fallback passes
   the original argument vector through without rewriting it.
3. **No hidden environment.** The native path uses the same per-user folders, environment
   variables, files (mode and owner on POSIX) and HTTP rules as the Python path. It never adds a
   new network destination or a new store.
4. **Prove it.** A new native command gets a test that runs it with `STRATA_CLI_PYTHON=off`, and a
   test of any failure it can produce. The fallback stays tested by the existing Python suite.
5. **Document the move.** Update the table above and `--native-status` in the same change.

`cargo test` in `terminal/crates/strata-cli` runs the Rust tests. The Python tests that drive the
CLI live in `terminal/tests/terminal` and must keep passing; the launcher must still work when no
`strata-native` binary is present (installed archives without one use the Python launcher).

The completion grammar is exported by `python terminal/tools/cli_grammar.py` to
`terminal/crates/strata-cli/grammar.json`; regenerate it with every grammar change.
`terminal/tests/terminal/test_rust_cli_grammar.py` fails when the checked-in document is stale and,
when a native binary is built, checks that its three scripts are byte-identical to the Python ones.

## Remaining work

All core Strust CLI commands (`launch`, `serve`, `chat`, `downloads`, `models`, `status`,
`monitor`, `logs`, `hub`, `families`, `estimate`, `qr`, `connect`, `connection`, `config`,
`presets`, `update --check`, `complete`, `install`, `topo`) are native Rust and run with zero
Python dependency when `strata.py` is absent. Optional legacy commands not used by standalone
Strust (e.g. background `downloads add|pause|resume|cancel|clear`) only fall back if
`strata.py` is present and `STRATA_CLI_PYTHON` is not `off`.
