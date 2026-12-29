# Dekopon decide provider

One Wasm component, two advisory capabilities with separate permissions: `decide.ask` for a script's own question and `decide.choose` for recorded tool facts.

## `decide ask`

```sh
decide ask --question "What does this message need?" \
  --answer reply --answer escalate --answer ignore --text "$message"
```

The question and the text are free text, each nonblank and at most 16 KiB. OpenRouter receives both, so grant `decide.ask` only where that is acceptable; [What happens to the text](#what-happens-to-the-text) says what it is asked to do with them. Answers follow the label rule below. `--model` is `jev` (default, and the one for private text) or `luna`. The command proposes `{backend, model, question, answers, text}` using the two pairs below, so policy can read the model. A URL or credential in the question or text is only words: neither can set the destination or authentication. Probabilities are printed when returned and never required.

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
