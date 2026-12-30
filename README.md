# Dekopon decide provider

Start with `decide.choose` for recorded tool facts. Grant `decide.ask` separately to send free text. Both commands return advice.

## Try it offline

Run `python3 examples/offline/run.py` with `decide-provider.wasm` in the checkout root and `dekopon-brokerd` 0.225.0 on PATH. The [exercise](examples/offline/run.py) needs Unix, Python 3.11+ and OpenSSL 3+. It uses a private temporary directory, a placeholder key and synthetic HTTPS replies on loopback. It spends no credits and leaves no running broker or grants.

To build the component, use rustup, Bash, jq and wasm-tools 1.264.0. Skip the clone if the sibling checkout already exists. Download the broker from [release 0.225.0](https://github.com/dekopon-agents/dekopon/releases/tag/v0.225.0). For Apple silicon use `aarch64-apple-darwin` in place of `x86_64-unknown-linux-gnu`. For Arm Linux use `aarch64-unknown-linux-gnu`.

```sh
git clone --depth 1 https://github.com/dekopon-agents/provider-workflows ../provider-workflows
rustup show
../provider-workflows/build.sh
dist=dekopon-0.225.0-x86_64-unknown-linux-gnu
url=https://github.com/dekopon-agents/dekopon/releases/download/v0.225.0
(
  cd target &&
  curl -fsSLO "$url/$dist.tar.gz" &&
  curl -fsSLO "$url/$dist.tar.gz.sha256" &&
  shasum -a 256 -c "$dist.tar.gz.sha256" &&
  tar -xzf "$dist.tar.gz" "$dist/dekopon-brokerd"
) && PATH="$PWD/target/$dist:$PATH" python3 examples/offline/run.py
```

The `offline` CI job runs this exercise on pull requests, merge groups and pushes to `main` using the component from `ci`. Expect `ok` from `dekopon-brokerd check --materialized broker.yaml` and warnings about the ungranted `decide.ask` and having only picks. Each case prints its POST count. For example, 200 rows take seven requests. One reply deliberately takes 46 seconds to check that the provider keeps 32 answers and stops before the next request.

The first command runs as `pilot` on agent `scout` inside Dekopon.

```sh
decide choose '{"backend":"openrouter-jev","model":"typesafe/jev-1.13","evidence":[{"tool":"bash","outcome":"failure","ageMs":17,"bytes":512,"pinned":false}],"labels":["retry","stop"],"requireProbabilities":false}'
```

The fixture returns `{"choice":"retry","backend":"openrouter-jev","model":"typesafe/jev-1.13"}`. The list cases add a Cedar rule allowing only `typesafe/jev-1.13` and `typesafe/jev-1.16` for `ask`. The exercise ends with the same 15 calls as the live check, using its own five-model policy and the loopback server.

## Check the models live

**This spends money** (estimated under one US cent for all 15 calls). With owner approval, put the same broker on PATH and pass the path to a private key file (0600) owned by the user running the broker. Only the broker reads the key. The check sends only made-up build rows and questions to OpenRouter. OpenAI's vendor may keep them to look for abuse.

```sh
export PATH="$PWD/target/$dist:$PATH"
python3 examples/offline/run.py --live --key-file FILE
```

Each of the five models in [run.py](examples/offline/run.py) gets three calls. The first asks yes or no on three rows, the second offers three labels with meanings on three rows, and the last asks yes or no on 32 rows. Each call prints `ok` or a diagnostic. The check runs all 15 and exits 1 if any call fails or any row is declined. It checks request acceptance and answer format without grading answers.

To reuse the runner, import `run.py` and use `with broker(component, models, key_file, endpoint) as sock:`. Supply an HTTPS origin or a function taking the request path and raw body bytes and returning (status, body bytes, header dictionary). Give a loopback fixture only a synthetic key file. `run(sock, argv, stdin=None)` takes the words after `decide` and optional input bytes. It returns the exit code, stdout bytes and stderr text. Omit stdin for no pipe or pass `b""` for an empty pipe.

## Set up choose only

The exercise does these steps in disposable copies with a placeholder key. No real key is needed.

1. Put [broker.yaml](examples/offline/broker.yaml), [secrets.yaml](examples/offline/secrets.yaml) and the component together. Copy [choose.cedar](examples/offline/choose.cedar) alone to `policy.cedar`. The gateway attests the fictional callers `pilot` and `observer`. Both can prompt `scout`, run `decide.choose` and use this secret for that command. Any process under the mapped UID can act as the gateway. Outside the exercise, keep that UID separate from the broker UID.
2. Provision the map's `secureFile` privately. In a writable staging mount at `/run/decide` (0700, broker-owned), the operator can run `dekopon-brokerd --config broker.yaml secret set drn:secret:example/decisions` as the broker UID and enter the key at the hidden prompt. Mount the resulting regular file (0600) read-only at `/run/decide/key` in the broker alone. Keep the value out of the gateway, agent workspace, Wasm, configuration and command arguments.
3. Select the secret by name under `agents.scout.credentials.decide.pick`. Neither command names a key, so the broker selects the single pick that Cedar's `secret.use` permits for the caller and capability. Zero or several eligible picks cause refusal. All callers sharing a key draw on the same OpenRouter account's credits and key limits. Separate Cedar permissions do not split billing.
4. Allow HTTPS POSTs to `https://openrouter.ai/api/v1/decisions`. The broker checks the destination before injecting the bearer header. The destination check changes only the base URL's port and checks that the second listener receives no connection.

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

The first filter prints numbers for confident answers either way. The second keeps the rows to review, including refusals. Include the full text of each row. With shorter excerpts, confident answers are wrong more often. Use `jq` or `grep` for counting, exact matching and comparing rows.

```json
{"choice":"yes","probabilities":{"no":0.03,"yes":0.97},"backend":"openrouter","model":"typesafe/jev-1.16","row":{"number":1412,"title":"Answers keep their tables"}}
```

Pipe one nonblank UTF-8 line per row. Output follows input order. A JSON object that `serde_json` can read as a value comes back byte for byte in `row`. Everything else comes back as a string, including objects with a lone surrogate escape or a number like `1e400`. This lets `jq` read the rest of the list. To judge one text, use `--text`. It ignores any pipe and omits `row`.

```sh
decide ask --question "What does this need?" --text "$message" \
  --answer reply --answer 'escalate=Needs immediate attention' --answer ignore
```

Give no answers for yes or no, or give 2–32 distinct labels following the rule for `choose`. The first `=` separates a label from its meaning. A plain label is its own meaning.

Use the exact `--model` name from [OpenRouter's decision models](https://openrouter.ai/api/v1/models?output_modalities=decisions). Lists and `--text` default to `typesafe/jev-1.16`. Use `--model typesafe/jev-1.13` to request the earlier model. Short names and moving `~` aliases are refused. The operator's policy decides which models are allowed. The proposal contains `{backend, model, question, answers, text}` with backend `openrouter` and null text for a pipe. The resolved name must match the request, optionally with a release date such as `-20260917`. A requested `:free` suffix may be absent from the reply.

All rows are checked before the first POST. Each request packs as many whole rows as fit in 16,384 encoded bytes, up to 32. Keys restart at `r1` in each batch. The state says `Each question carries its own row. Judge each row alone.` Each question repeats the criteria, if any, and ends with a new line containing `The row: ` followed by the row as text, even for JSON input. Rows in the same request are visible to the model together.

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

Every request, from either command for every model, carries `"provider": {"zdr": true, "data_collection": "deny"}`: OpenRouter is asked to use only a vendor that promises not to keep what it is sent. OpenRouter's [list of zero-retention endpoints](https://openrouter.ai/api/v1/endpoints/zdr) distinguishes safety retention by endpoint.

- Use `typesafe/jev-1.16` or `typesafe/jev-1.13` for private text. The list showed one endpoint for Jev 1.16 on 2026-12-29, without safety retention. Jev 1.13 also had an endpoint without safety retention on 2026-12-24.
- On 2026-12-24, `openai/gpt-6-luna-decisions` listed one endpoint with safety retention. OpenAI's vendor may keep any text, flagged or not, to look for abuse. The two fields do not prevent that unless the OpenRouter account is set to "ZDR only", which refuses that model instead.

A 404 from OpenRouter is reported as no vendor offering that promise. OpenRouter [may itself keep content it flags as abuse material](https://openrouter.ai/docs/guides/features/zdr), even on zero-retention traffic.

## Request and answer

Both commands POST to `/api/v1/decisions`. For `choose` the state is evidence, and for `ask --text` it is the text. Both use a single question keyed `decision`. A choice question maps each label to its meaning in `criteria`. Yes or no uses `noul`, the probability of yes. At 0.5 or higher the choice is yes. The probability of no is its complement rounded to six decimal places.

A success has `{choice, probabilities?, backend, model}`. A refusal has `{refused:true, reason, backend, model}` and no choice. A piped answer also has `row`. The output model is the resolved name after HTTP success. Choice probabilities, when supplied, must cover exactly the offered labels, be finite and in [0,1], and sum to 1 within the command’s tolerance. `choose` allows a difference of **0.01**. For `ask` the tolerance is **max(0.01, 0.005 × number of labels) + 1e-9** to allow two-decimal rounding and floating-point error. Missing or null probabilities are omitted.

Only `choose` can require probabilities. Jev's [Decisions reference](https://openrouter.ai/docs/api/api-reference/decisions/submit-a-decisions-request) shows optional choice probabilities. A missing required distribution for Jev produces a refusal after HTTP. Luna's probability support is unverified, so requiring probabilities with Luna produces a refusal before HTTP. Offline tests do not establish live vendor behavior. All decisions are advisory. Cedar evaluates permissions separately.
