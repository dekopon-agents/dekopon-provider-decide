# Decide for Dekopon

Lets a [Dekopon](https://github.com/dekopon-agents/dekopon) agent ask a small model at
[OpenRouter](https://openrouter.ai) for a yes or no, or to pick a label. `decide choose` sends only facts
about the tools a script ran, and the labels. `decide ask` sends a question and whatever text it is about.
The answer is advice for the script. It permits nothing.

```sh
gh pr list -R owner/repo --json number,title --jq '.[]' |
  decide ask --question "Would somebody using the app notice this change?"
```

## Try the config

The files in [`examples/offline`](examples/offline) set up both commands. On Unix with `dekopon-brokerd`,
Python 3.11+ and OpenSSL 3+ on your path, this checks them against a pretend OpenRouter and spends nothing.

```sh
git clone --depth 1 https://github.com/dekopon-agents/dekopon-provider-decide
cd dekopon-provider-decide
curl -fsSLO https://github.com/dekopon-agents/dekopon-provider-decide/releases/latest/download/decide-provider.wasm
python3 examples/offline/run.py
```

## Use your own

1. **Copy** `broker.yaml`, `secrets.yaml` and `choose.cedar` (as `policy.cedar`) beside the plugin.
   Use a broker-owned directory (0710) whose group includes the gateway user so it can reach the socket.
   Make the broker user the owner of the files and set mode 0600 on all three. Put in your gateway's
   user ID, your chat's namespace, your people and your agent.
2. **Store an OpenRouter key.** Create `/run/decide` with mode 0700, owned by the broker user. As that
   user, run this and type the key when it asks.

   ```sh
   dekopon-brokerd --config broker.yaml secret set drn:secret:example/decisions
   ```

   Mount `/run/decide/key` (0600) read-only in the broker alone. The broker adds the key to each request,
   so the agent never sees it.

3. **To allow free text too,** read the next section, then append `ask.cedar` to `policy.cedar`.
   Replace `pilot` and `scout` in both permits with your principal and agent.
4. **[Pin by digest](https://dekopon-agents.github.io/providers/ship/#install)** in `providers.yaml`
   using `ghcr.io/dekopon-agents/provider-decide`. In `broker.yaml`, replace the `providers:` line with
   `providerSet: {lockPath: providers.lock.yaml, storePath: store}`. As the broker user, check the
   config and fill the lock and store before starting the broker.

   ```sh
   dekopon-brokerd check broker.yaml --provider-set providers.yaml --store checkstore
   dekopon-brokerd provider sync --provider-set providers.yaml --lock-file providers.lock.yaml --store store
   ```

Start with the example in `decide choose --help`. The `decide:*` group includes `ask`. To send text
with this key, `ask` also needs its own `secret.use` permit.

## What it leaves open

- **`ask` sends its question, labels, meanings and text to OpenRouter and the model's vendor,** chat
  messages included. Each request asks for a vendor that promises not to keep them.
- **Use `typesafe/jev-1.16` or `typesafe/jev-1.13` for private text.** OpenAI's vendor may keep any text
  sent to `openai/gpt-6-luna-decisions` to look for abuse despite that request, as OpenRouter's
  [list](https://openrouter.ai/api/v1/endpoints/zdr) showed on 24 December 2026. Setting your OpenRouter
  account to "ZDR only" refuses that model. OpenRouter itself
  [may keep content it flags as abuse](https://openrouter.ai/docs/guides/features/zdr).
- **What runs as the gateway's user can speak for all your people.** Run the broker as another user.
- **Everybody who shares the key spends the same credits.** To limit which models they can use, add a
  `forbid` on `context.request.body.model`, like `ask-models` in [`run.py`](examples/offline/run.py).

## Licence

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), as you choose.

Report a security hole
[privately, in the main repository](https://github.com/dekopon-agents/dekopon/security/advisories/new),
not in a public issue.
