# Guidance for coding agents

This repository builds one advisory OpenRouter Decisions Wasm component. This file and its linked documents are the whole contract, including for an agent in a bare checkout. Read [README.md](README.md) for its interface, limitations, and validation tolerance. Core's [boundaries](https://github.com/dekopon-agents/dekopon/blob/main/AGENTS.md#boundaries-that-must-survive), [Rust guidelines](https://github.com/dekopon-agents/dekopon/blob/main/AGENTS.md#rust-guidelines), and [comments](https://github.com/dekopon-agents/dekopon/blob/main/AGENTS.md#comments) apply. No releases, grants, bindings, live calls, or version bumps without owner approval.

## Boundaries

- Outputs are advisory script data, never Cedar permissions. The only destination is the owner's `providerSettings.decide.baseUrl` or the OpenRouter default; the broker's grant decides whether egress is allowed.
- No input sets the destination or a credential. `decide.choose` refuses free text; `decide.ask` sends its question, criteria and rows or text as plain words, whatever they contain, under its own permission so a `decide.choose` grant never sends chat text. Never set `authorization` in the guest; the broker injects it after destination validation. Never echo a secret in errors, and never a response body. The one part of a body that may be quoted is OpenRouter's `error.message`, on one line, without control characters, cut at 300 characters. Never `error.metadata`: it can hold the text that was sent.
- Every request goes to `/api/v1/decisions` and carries `"provider": {"zdr": true, "data_collection": "deny"}`, for both commands and every model. `typesafe/jev-1.13` has an endpoint that promises not to keep the text. OpenAI's vendor may keep any text, flagged or not, to look for abuse. The two fields do not prevent it. Keep this warning in `decide ask --help`. A 404 has its own error. Never promise that text "is not kept".
- Only native OpenRouter Decisions models are accepted. No direct OpenAI endpoint or chat fallback. `choose` keeps its two backend/model pairs and single choice question. The [Decisions reference](https://openrouter.ai/docs/api/api-reference/decisions/submit-a-decisions-request) documents optional Jev probabilities. Probability-required Luna requests refuse before HTTP until an authorized live probe establishes support.
- `ask` accepts exact names under backend `openrouter`. Validate the resolved model and every answer before printing a batch. A refusal has no choice. Keep rows as strings on the wire and preserve JSON object bytes on output. Preflight the entire pipe with bounded memory. Respect the 16,384-byte policy limit including JSON escaping, 32 rows per request, 32 requests and the 45-second cutoff for starting requests. Never retry. Keep completed lines on failure.

## Build and verify

The shared [provider-workflows](https://github.com/dekopon-agents/provider-workflows) job is `ci / validate`. Clone it as a sibling in a bare checkout with `git clone --depth 1 https://github.com/dekopon-agents/provider-workflows ../provider-workflows`. Before pushing run:

```console
cargo fmt --all --check
cargo deny --all-features check bans licenses sources advisories
cargo clippy -p dekopon-decide-provider --all-targets --locked -- -D warnings
cargo clippy -p dekopon-decide-provider --lib --target wasm32-unknown-unknown --locked -- -D warnings
RUSTDOCFLAGS='-D warnings' cargo doc -p dekopon-decide-provider --no-deps --locked
../provider-workflows/build.sh
DEKOPON_PROVIDER_COMPONENT="$PWD/decide-provider.wasm" cargo test -p dekopon-decide-provider --locked
```

`build.sh` uses this checkout's target. Built-component tests must read `DEKOPON_PROVIDER_COMPONENT` with `expect`, never skip or silently fall back. Use the published testkit's `Harness` and `Native::requests()`; assert full URI/body, one call, and no guest authorization header for requests. Name native-only tests as such. Match typed errors rather than Display. Use synthetic credentials only. Keep SDK and testkit pinned to `=0.106.0` for broker compatibility. Test a single request through the component, multiple requests with a controlled clock and send closure, and the offline broker cases and 18 synthetic probes with `python3 examples/offline/run.py` and the broker in the README. No `CHANGELOG.md` change in a feature PR; commit has one physical `Changelog:` trailer per user-facing entry. PRs never push main.

Run `python3 examples/offline/run.py --live --key-file FILE` only with explicit owner approval. A live check is worthwhile before a release that changes requests or the models we name. Include the approved run’s output in the pull request. Never send a key to GitHub Actions or schedule these checks.
