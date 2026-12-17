# agent-rs

A minimal coding agent in Rust, forked from
[mini-swe-agent-rs](https://github.com/Wiselfx/mini-swe-agent-rs). It keeps the
agent loop, the model providers, and the local bash environment, and nothing
else.

## What it includes

- The agent loop and context compaction (`src/agents/`)
- Multi-provider models over native HTTP: Anthropic Messages, OpenAI-compatible
  endpoints, OpenRouter, Portkey, and Requesty (`src/models/`)
- The local bash environment (`src/environments/local.rs`)
- The interactive CLI (`mini`) and its session/config plumbing

Removed: the Docker, Singularity, Bubblewrap, Contree and SWE-ReX
environments, the SWE-bench and ProgramBench runners, the inspector and
config-utility binaries, and the roulette model.

## Build

```bash
cargo build
./target/debug/mini -t "Explain what this repository does"
```

## Test

```bash
cargo test --tests
```

Config files live in `config/` (`default.yaml`, `mini.yaml`,
`mini_textbased.yaml`), merged left to right with `-c`.

Licensed under MIT, see `LICENSE.md`.
