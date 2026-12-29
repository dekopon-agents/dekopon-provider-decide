# Dekopon decide provider

Start with `decide.choose` for recorded tool facts. Grant `decide.ask` separately to send free text. Both commands return advice.

## Try it offline

With `decide-provider.wasm` in the checkout root and `dekopon-brokerd` on PATH, run `python3 examples/offline/run.py` there. Expect `ok`, then `pilot decide choose retry (1 POST)` and `pilot decide ask ungranted (0 POST)`. The [exercise](examples/offline/run.py) needs Unix, Python 3.11+ and OpenSSL 3+. It uses a private temporary directory, a placeholder key and synthetic HTTPS replies on loopback. It spends no credits and leaves no running broker or grants.

To build the tested pair from scratch, use rustup, Bash, jq and wasm-tools 1.264.0. Fetching tools and build dependencies can require network access. Skip the clone if the sibling checkout already exists.

```sh
git clone --depth 1 https://github.com/dekopon-agents/provider-workflows ../provider-workflows
rustup show
../provider-workflows/build.sh
rustup toolchain install 1.100.1 --profile minimal
cargo +1.100.1 install --locked --debug --root "$PWD/target/local" \
  --target-dir "$PWD/target/broker" --version 0.183.0 dekopon-brokerd
export PATH="$PWD/target/local/bin:$PATH"
python3 examples/offline/run.py
```

The exercise checks **decide 0.3.0** with **dekopon-brokerd 0.183.0**. It copies the component and configuration, substitutes the local UID and absolute key path, and runs `dekopon-brokerd check --materialized broker.yaml` in that directory. The warnings about the ungranted `decide.ask` and having only picks are expected. This check reads local material without calling OpenRouter.

Before starting the broker, the exercise points the base URL, HTTP scope and key binding at the same local TLS server and trusts its temporary certificate. It sends this first command through the broker as `pilot` on agent `scout` (the `decide` command runs inside Dekopon).

```sh
decide choose '{"backend":"openrouter-jev","model":"typesafe/jev-1.13","evidence":[{"tool":"bash","outcome":"failure","ageMs":17,"bytes":512,"pinned":false}],"labels":["retry","stop"],"requireProbabilities":false}'
```

The fixture returns `{"choice":"retry","backend":"openrouter-jev","model":"typesafe/jev-1.13"}`. The exercise checks the request and reply and prints these results.

```text
Choose only
pilot decide choose retry (1 POST)
pilot decide ask ungranted (0 POST)
With ask.cedar
pilot decide ask reply (1 POST)
observer decide choose retry (1 POST)
observer decide ask ungranted (0 POST)
Different destination
pilot decide choose denied (0 POST)
```

## Set up choose only

The exercise does these steps in disposable copies with `offline-placeholder`. No real key is needed.

1. Put [broker.yaml](examples/offline/broker.yaml), [secrets.yaml](examples/offline/secrets.yaml) and the component together. Copy [choose.cedar](examples/offline/choose.cedar) alone to `policy.cedar`. The gateway attests the fictional callers `pilot` and `observer`. Both can prompt `scout`, run `decide.choose` and use this secret for that command. Any process under the mapped UID can act as the gateway. Outside the exercise, keep that UID separate from the broker UID.
2. Provision the map's `secureFile` privately. In a writable staging mount at `/run/decide` (0700, broker-owned), the operator can run `dekopon-brokerd --config broker.yaml secret set drn:secret:example/decisions` as the broker UID and enter the key at the hidden prompt. Mount the resulting regular file (0600) read-only at `/run/decide/key` in the broker alone. Keep the value out of the gateway, agent workspace, Wasm, configuration and command arguments.
3. Select the secret by name under `agents.scout.credentials.decide.pick`. Neither command names a key, so the broker selects the single pick that Cedar's `secret.use` permits for the caller and capability. Zero or several eligible picks cause refusal. All callers sharing a key draw on the same OpenRouter account's credits and key limits. Separate Cedar permissions do not split billing.
4. Configure limits for both commands. Each invocation allows one HTTPS POST to `https://openrouter.ai/api/v1/decisions` within 15 seconds, 65,536 request bytes and 16,384 response bytes. The broker checks the destination before injecting the bearer header. The last exercise changes only the base URL's port and checks that the second listener receives no connection.

## Opt in to free text

The HTTP limits and bearer binding cover both commands. Only Cedar grants access. Both commands are labelled read-only, so name each action explicitly. The exercise appends [ask.cedar](examples/offline/ask.cedar) to the temporary policy to allow **only pilot via scout** to run `decide.ask` and use the key for it. The entire question, answer labels and supplied text leave the installation on a real request, including any chat content placed in them. Review [what happens to the text](#what-happens-to-the-text) before opting in.

## `decide ask`

```sh
decide ask --question "What does this message need?" \
  --answer reply --answer escalate --answer ignore --text "$message"
```

OpenRouter receives the question and text, each nonblank and at most 16 KiB. Answers follow the label rule below. `--model` is `jev` (default) or `luna`. The command proposes `{backend, model, question, answers, text}` using the two pairs below, so policy can read the model. A URL or credential in the question or text is only words. Neither can set the destination or authentication. Probabilities are printed when returned and never required.

## `decide choose`

Input is `{backend, model, evidence, labels, requireProbabilities}`. The two allowed pairs are `openrouter-luna` / `openai/gpt-6-luna-decisions` and `openrouter-jev` / `typesafe/jev-1.13`. Evidence is an array of 1–256 records with exactly `{tool, outcome, exitStatus?, ageMs, bytes, pinned}`: `tool` is `bash` or `none`, `outcome` is `success`, `failure` or `none`, `exitStatus` when present is a u8, age and bytes are nonnegative u64, and pinned is a boolean. Labels are 2–32 distinct strings of 1–128 ASCII letters, digits, `-`, `_` or `.`. Unknown fields, free text and URLs refuse before HTTP; no original conversation text, credentials or arbitrary notes are accepted. The operator may set `providerSettings.decide.baseUrl` (default `https://openrouter.ai`); the broker still enforces its destination grant and injects credentials. No input field sets the URL or authentication.

## What happens to the text

Every request, from either command and for either model, carries `"provider": {"zdr": true, "data_collection": "deny"}`: OpenRouter is asked to use only a vendor that promises not to keep what it is sent. The two models differ, as OpenRouter's [list of zero-retention endpoints](https://openrouter.ai/api/v1/endpoints/zdr) showed on 2026-12-24:

- `jev` has an endpoint there without safety retention, and with both fields set its text goes only to an endpoint like that. Use it for private text.
- `luna` has one endpoint, with safety retention: its vendor may keep any text, flagged or not, to look for abuse. The two fields do not prevent that unless the OpenRouter account is set to "ZDR only", which refuses `luna` instead.

A 404 from OpenRouter is reported as no vendor offering that promise. OpenRouter [may itself keep content it flags as abuse material](https://openrouter.ai/docs/guides/features/zdr), even on zero-retention traffic.

## Request and answer

The adapter POSTs to `/api/v1/decisions`, with a single keyed `decision` choice question, stable labels as criteria and evidence as state; `ask` sends its question as the instructions and its text as the state. The answer is exactly one JSON line for either command: success `{choice, probabilities?, backend, model}` or refusal `{refused:true, reason, backend, model}`. `model` on response is the resolved model when HTTP succeeded. A distribution is present only when returned by the native endpoint, must cover exactly the offered labels with finite values in [0,1] and total within **0.01** of 1. Missing probabilities are not fabricated. Invalid input, malformed output, unknown choice, unsupported profile, and network failures produce bounded errors. A missing or null *required* distribution produces a refusal without a choice. Jev's [OpenRouter Decisions reference](https://openrouter.ai/docs/api/api-reference/decisions/submit-a-decisions-request), read 2026-12-24, shows optional probabilities on a choice answer and resolved model `typesafe/jev-1.13-20260917`. Luna's slug comes from IDEA-0009 research (2026-10-07); its probability support remains unverified pending a separately authorized live probe. Requests requiring probabilities on Luna refuse **before HTTP**. A missing/null required Jev distribution refuses after HTTP. No vendor refusal wire variant is assumed. A decision cannot grant permission; Cedar evaluates separately.

The single host HTTP call consumes the broker's invocation limits. There is no guest retry, independent budget, or cross-invocation allowance. Offline fixture tests do not establish the real vendor's behavior.
