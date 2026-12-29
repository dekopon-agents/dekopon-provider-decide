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

The exercise checks the built component with **dekopon-brokerd 0.183.0**. It copies the component and configuration, substitutes the local UID and absolute key path, and runs `dekopon-brokerd check --materialized broker.yaml` in that directory. The warnings about the ungranted `decide.ask` and having only picks are expected. This check reads local material without calling OpenRouter.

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
pilot decide ask yes (2 POST)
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
4. Allow HTTPS POSTs to `https://openrouter.ai/api/v1/decisions`. The broker checks the destination before injecting the bearer header. The last exercise changes only the base URL's port and checks that the second listener receives no connection.

The example sizes the shared limits for a list. A `choose` invocation still makes at most one request.

| Setting | Why |
| --- | --- |
| `http.maxRequests: 32` | Allow all batches in a command. |
| Binding `maxInjections: 32` | Allow the broker to add the key to each POST. The default is one use per command and stops the second POST. |
| `http.maxRequestBytes: 65536` | Allow a full evidence request for `choose`. The smaller `ask` body limit keeps the model readable by policy. |
| `http.maxResponseBytes: 65536` | Leave room for all the answers and their probabilities. |
| `timeoutMs: 60000` | Give the command one minute, including reading input and finishing a request already in progress. |
| `hostLimits.maxTimeoutMs: 60000` | Raise the broker's default 30-second ceiling. It refuses to start if a timeout exceeds the ceiling. |

## Opt in to free text

The HTTP limits and bearer binding cover both commands. Only Cedar grants access. Both commands are labelled read-only, so name each action explicitly. The exercise appends [ask.cedar](examples/offline/ask.cedar) to the temporary policy to allow **only pilot via scout** to run `decide.ask` and use the key for it. The entire question, labels, meanings and supplied rows or text leave the installation on a real request, including any chat content placed in them. Review [what happens to the text](#what-happens-to-the-text) before opting in.

## `decide ask`

```sh
gh pr list -R owner/repo --json number,title --jq '.[]' \
  | decide ask --question "Would somebody using the app notice this change?" > judged || status=$?
jq -r 'select(.probabilities[.choice]? >= 0.9) | .row.number' < judged
jq -c 'select((.probabilities[.choice]? // 0) < 0.9) | .row' < judged
exit "${status:-0}"
```

The first filter prints numbers for confident answers either way. The second keeps the rows to review, including refusals. Each answer concerns one row's own words. Use `jq` or `grep` for counting, exact matching and comparing rows.

```json
{"choice":"yes","probabilities":{"no":0.03,"yes":0.97},"backend":"openrouter","model":"typesafe/jev-1.13-20260917","row":{"number":1412,"title":"Answers keep their tables"}}
```

Pipe one nonblank UTF-8 line per row. Output follows input order. A JSON object comes back byte for byte in `row`. Anything else comes back as a JSON string. To judge one text, use `--text`. It ignores any pipe and omits `row`.

```sh
decide ask --question "What does this need?" --text "$message" \
  --answer reply --answer 'escalate=Needs immediate attention' --answer ignore
```

Give no answers for yes or no, or give 2–32 distinct labels following the rule for `choose`. The first `=` separates a label from its meaning. A plain label is its own meaning.

Use the exact `--model` name from [OpenRouter's decision models](https://openrouter.ai/api/v1/models?output_modalities=decisions). The default is `typesafe/jev-1.13`. Short names and moving `~` aliases are refused. The operator's policy decides which models are allowed. The proposal contains `{backend, model, question, answers, text}` with backend `openrouter` and null text for a pipe. The resolved name must match the request, optionally with a release date such as `-20260917`. A requested `:free` suffix may be absent from the reply.

All rows are checked before the first POST. Each request packs as many whole rows as fit in 16,384 encoded bytes, up to 32. The question and criteria repeat for each row. Keys restart at `r1` in each batch. Each `state.rows` value is text, even for JSON input, so numbers and nulls inside a row cannot make the body unreadable to policy. Each question ends with its own instruction such as `Answer for row r1 only.` Rows in the same request are visible to the model together.

| Exit | Result |
| --- | --- |
| 0 | All rows answered, including any “no”. |
| 1 | The model declined rows, or a request failed. Declined rows print `refused: true` and processing continues. |
| 2 | Invalid input or more than 32 requests needed. Nothing sent. |
| 75 | Busy or rate limited. Check stderr for a wait. |
| 124 | Timed out. No new request starts 45 seconds or more after the command starts, including input time. |

A failed request stops the command without retry. One malformed answer invalidates the batch. Keep the printed lines and resume at the next row, numbered from one. The provider reports that number on stderr for a pipe. A broker policy, request limit or deadline can stop a call with its own diagnostic instead. A deployment allowing only one request can still judge a single batch. On a longer list the first batch's output survives.

## `decide choose`

Input is `{backend, model, evidence, labels, requireProbabilities}`. The two allowed pairs are `openrouter-luna` / `openai/gpt-6-luna-decisions` and `openrouter-jev` / `typesafe/jev-1.13`. Evidence is an array of 1–256 records with exactly `{tool, outcome, exitStatus?, ageMs, bytes, pinned}`: `tool` is `bash` or `none`, `outcome` is `success`, `failure` or `none`, `exitStatus` when present is a u8, age and bytes are nonnegative u64, and pinned is a boolean. Labels are 2–32 distinct strings of 1–128 ASCII letters, digits, `-`, `_` or `.`. Unknown fields, free text and URLs refuse before HTTP; no original conversation text, credentials or arbitrary notes are accepted. The operator may set `providerSettings.decide.baseUrl` (default `https://openrouter.ai`); the broker still enforces its destination grant and injects credentials. No input field sets the URL or authentication.

## What happens to the text

Every request, from either command for every model, carries `"provider": {"zdr": true, "data_collection": "deny"}`: OpenRouter is asked to use only a vendor that promises not to keep what it is sent. For example, OpenRouter's [list of zero-retention endpoints](https://openrouter.ai/api/v1/endpoints/zdr) showed these differences on 2026-12-24.

- `typesafe/jev-1.13` has an endpoint there without safety retention, and with both fields set its text goes only to an endpoint like that. Use it for private text.
- `openai/gpt-6-luna-decisions` has one endpoint with safety retention. OpenAI's vendor may keep any text, flagged or not, to look for abuse. The two fields do not prevent that unless the OpenRouter account is set to "ZDR only", which refuses that model instead.

A 404 from OpenRouter is reported as no vendor offering that promise. OpenRouter [may itself keep content it flags as abuse material](https://openrouter.ai/docs/guides/features/zdr), even on zero-retention traffic.

## Request and answer

Both commands POST to `/api/v1/decisions`. For `choose` the state is evidence, and for `ask --text` it is the text. Both use a single question keyed `decision`. A choice question maps each label to its meaning in `criteria`. Yes or no uses `noul`, the probability of yes. At 0.5 or higher the choice is yes. The probability of no is its complement rounded to six decimal places.

A success has `{choice, probabilities?, backend, model}`. A refusal has `{refused:true, reason, backend, model}` and no choice. A piped answer also has `row`. The output model is the resolved name after HTTP success. Choice probabilities, when supplied, must cover exactly the offered labels, be finite and in [0,1], and total 1 within **0.01**. Missing or null probabilities are omitted.

Only `choose` can require probabilities. Jev's [Decisions reference](https://openrouter.ai/docs/api/api-reference/decisions/submit-a-decisions-request) shows optional choice probabilities. A missing required distribution for Jev produces a refusal after HTTP. Luna's probability support is unverified, so requiring probabilities with Luna produces a refusal before HTTP. Offline tests do not establish live vendor behavior. All decisions are advisory. Cedar evaluates permissions separately.
