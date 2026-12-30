# Guidance for coding agents

[Dekopon's](https://github.com/dekopon-agents/dekopon/blob/main/AGENTS.md) boundaries, Rust guidelines and
rules for comments apply here.
[provider-workflows](https://github.com/dekopon-agents/provider-workflows#build-locally) builds the
component.

- `decide choose` never takes free text, so that a permit for it never sends chat text. That is what `ask`
  and its own permit are for.
- Never print OpenRouter's `error.metadata`.
- Never say that text "is not kept". Keep the warning about OpenAI's vendor in `decide ask --help`.
- Requiring probabilities from Luna stays refused until a live check shows that it gives them.
- Releases, grants, bindings, version bumps and live calls need owner approval except for the one run below.
- `python3 examples/offline/run.py --live --key-file FILE` spends the owner's money. One run of up to a
  US cent is allowed after each release that changes how `ask` asks the models. Whoever plans that change
  plans the run. Never schedule it, and never put a key in GitHub Actions.
