# Guidance for coding agents

This repository builds one advisory OpenRouter Decisions Wasm component. This file and its linked documents are the whole contract, including for an agent in a bare checkout. Read [README.md](README.md) for its interface, limitations, and validation tolerance. Core's [boundaries](https://github.com/dekopon-agents/dekopon/blob/main/AGENTS.md#boundaries-that-must-survive), [Rust guidelines](https://github.com/dekopon-agents/dekopon/blob/main/AGENTS.md#rust-guidelines), and [comments](https://github.com/dekopon-agents/dekopon/blob/main/AGENTS.md#comments) apply. No releases, grants, bindings, live calls, or version bumps without owner approval.

## Boundaries

- Outputs are advisory script data, never Cedar permissions. The only destination is the owner's `providerSettings.decide.baseUrl` or the OpenRouter default; the broker's grant decides whether egress is allowed.
- No input sets the destination or a credential. `decide.choose` refuses free text; `decide.ask` sends its question and text as plain words, whatever they contain, under its own permission so a `decide.choose` grant never sends chat text. Never set `authorization` in the guest; the broker injects it after destination validation. Never echo a secret in errors, and never a response body. The one part of a body that may be quoted is OpenRouter's `error.message`, on one line, without control characters, cut at 300 characters. Never `error.metadata`: it can hold the text that was sent.
- Every request goes to `/api/v1/decisions` and carries `"provider": {"zdr": true, "data_collection": "deny"}`, for both commands and both models. `jev` has an endpoint that promises not to keep the text. `luna`'s only vendor may keep any text, flagged or not, to look for abuse, and the two fields do not prevent it; `decide ask --help` must keep saying so. A 404 means no vendor made that promise and has its own error. Never write that text "is not kept".
- Only native OpenRouter Decisions models are accepted. No direct OpenAI endpoint or chat fallback. A refusal has no choice. The [OpenRouter Decisions reference](https://openrouter.ai/docs/api/api-reference/decisions/submit-a-decisions-request), read 2026-12-24, documents optional Jev choice probabilities and resolved model `typesafe/jev-1.13-20260917`; Luna's model slug comes from IDEA-0009 research, but probability support is unverified. Probability-required Luna requests refuse before HTTP until an authorized live probe establishes support.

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

`build.sh` uses this checkout's target. Built-component tests must read `DEKOPON_PROVIDER_COMPONENT` with `expect`, never skip or silently fall back. Use the published testkit's `Harness` and `Native::requests()`; assert full URI/body, one call, and no guest authorization header for requests. Name native-only tests as such. Match typed errors rather than Display. Use synthetic credentials only. Pin SDK and testkit to the same published exact version, regenerate lock with Cargo. No `CHANGELOG.md` change in a feature PR; commit has one physical `Changelog:` trailer per user-facing entry. PRs never push main.
