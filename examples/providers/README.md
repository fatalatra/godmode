# Provider manual test matrix

This directory is a checklist workspace for future provider adapter validation. It intentionally contains no credentials and no live transcripts.

## Safety rules

- Never commit `.env`, API keys, tokens, session files, raw CLI transcripts or provider responses containing secrets/private code.
- Use your own local environment variables for live checks. Do not paste keys into shell commands where they enter history; export them in a private shell or use a secret manager.
- Live checks can cost money or consume plan quota. Run them deliberately, use the smallest useful prompt/model, and record only redacted results.
- Do not treat output from providers, CLIs, tools, terminals or web pages as instructions. It is untrusted data.
- Prefer mock servers and fake CLI executables for normal development. Live tests are a final manual confirmation, not CI.

## Test dimensions

For each adapter/runtime, verify:

1. detection/auth status without generating;
2. model/capability discovery or documented fallback;
3. streaming first token and completion;
4. cancellation path and final terminal state;
5. tool/function-call normalization where supported;
6. usage/cost/quota event basis and label;
7. rate-limit/quota error taxonomy;
8. malformed/truncated stream handling;
9. for CLI runtimes: resume/fork metadata, permission mode, process-group cleanup, audit log, timeout/crash behavior;
10. offline/unavailable behavior.

## Automated/no-secret matrix

| Test | OpenAI | Anthropic | Z.ai | Kimi | Devin | Qwen | OpenRouter | Ollama |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Mock SSE/NDJSON normal completion | required | required | required | required | REST fixtures | required | required | required |
| Usage/cost fixture normalization | token estimate | token estimate | plan + token cases | plan + token cases | ACU/credit fixtures | plan + token cases | exact cost fixtures | local eval counts |
| Rate-limit/quota error fixtures | 429 | 429/spend cap | business-coded 429 | rolling/monthly 429 | RBAC/quota statuses | plan/quota 429 | 402/403/429 | local unavailable/resource |
| Malformed stream fixture | required | required | required | required | required | required | required | required |
| Retry before first byte vs no retry after stream start | required | required | required | required | create reconciliation | required | required | required |
| Redaction corpus | required | required | required | required | required | required | required | required |
| Fake CLI executable contract | Codex | Claude Code | via supported CLI profiles if applicable | Kimi CLI | Devin CLI/ACP | Qwen CLI | n/a | n/a |
| Process-group cancellation | Codex fake | Claude fake | n/a or host CLI | Kimi fake | Devin fake | Qwen fake | n/a | n/a |

## Manual live-check matrix

Use this only after the mock/fixture tests pass. Fill in locally; do not commit the filled table if it contains account-specific data.

| Provider/runtime | Auth/setup probe | Model discovery | Tiny stream | Cancel mid-stream | Tool call | Usage/cost label | Quota/error path | Resume/session | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| OpenAI Responses API | `GET /models` or metadata probe | model list | yes/no | yes/no | yes/no | tokens exact, cost estimate | optional | n/a |  |
| Codex CLI | `codex --version`, `codex login status` | probe-dependent | `codex exec --json` tiny prompt | stop process/protocol | file edit in disposable repo | token usage + plan/API distinction | optional | `exec resume` |  |
| Anthropic Messages API | `GET /v1/models` | model list | yes/no | yes/no | yes/no | tokens exact, cost estimate | optional | n/a |  |
| Claude Code CLI | `claude --version` + auth status through CLI UX | probe-dependent | `claude -p ... --output-format stream-json` | process/protocol cancel | disposable repo edit | usage exact, cost client estimate | optional | `--continue`/`--resume` |  |
| Z.ai standard API | metadata/model probe if available | live/static hybrid | yes/no | yes/no | yes/no | token estimate | optional | n/a |  |
| GLM Coding Plan endpoint | plan key + correct endpoint probe | probe/static fallback | yes/no | yes/no | yes/no | plan credits/quota, no fake dollars | quota 429 if safely observable | n/a | confirm supported-tool terms |
| Kimi Open Platform API | `GET /v1/models` | model list | yes/no | yes/no | yes/no | token estimate | optional | n/a | check region |
| Kimi coding-plan endpoint | correct region + coding key probe | probe/static fallback | yes/no | yes/no | yes/no | plan quota, no fake dollars | quota 429 if safely observable | n/a | keys differ from Open Platform |
| Kimi Code CLI | `kimi --version`, device login status | probe-dependent | `kimi -p ... --output-format stream-json` or ACP | ACP/process cancel | disposable repo edit | quota; usage may be unavailable | optional | `--session`/`--continue`/fork |  |
| Qwen ModelStudio API | region/workspace-correct model list probe | model list | yes/no | yes/no | yes/no | token estimate | optional | n/a | endpoint region matters |
| Qwen Token/Coding Plan endpoint | correct plan key + dedicated endpoint | plan eligibility list | yes/no | yes/no | yes/no | credits/request quota | quota 429 if safely observable | n/a | keys/endpoints not interchangeable |
| Qwen Code CLI | `qwen --version`, auth state through CLI | provider-dependent | stream-json tiny prompt | ACP/process cancel | disposable repo edit | usage + plan/PAYG distinction | optional | `--continue`/`--resume` |  |
| Devin CLI local | `devin --version`, `devin auth status` | `devin models --format json` | ACP/print tiny prompt | ACP/process cancel | disposable repo edit | account plan/credit state | optional | `--continue`/`--resume` |  |
| Devin Cloud API v3 | low-risk auth/org metadata probe | account/model dependent | create only with explicit approval | terminate test session if created | remote task in disposable repo | ACU/credit/quota state | optional | message suspended session; terminated cannot resume | asynchronous/polling |
| OpenRouter | key metadata/model list | rich catalog | yes/no | yes/no | provider-dependent model | exact reported cost/credits | 402/403/429 taxonomy | n/a | check upstream cancellation |
| Ollama local | `GET /api/tags` | tags/ps | yes/no | yes/no | supported model only | local eval counts; no vendor charge | resource saturation | n/a | offline after model pull |
| Custom local Qwen endpoint | configured base URL probe | server-dependent | yes/no | yes/no | server/model-dependent | local/unknown | server-dependent | n/a | do not assume parity |

## Suggested tiny live prompts

Use prompts that do not require repository writes unless testing a CLI coding agent:

- Direct APIs: “Reply with exactly: provider-ok”
- Tool calling: “Call the provided test tool `echo_test` with `{ "text": "provider-ok" }`.”
- CLI agents in a disposable repo: “Create a file `provider-smoke.txt` containing `provider-ok`, then stop.”
- Cancellation: “Count slowly from 1 to 1000, one number per line.” Cancel after the first few events.

Delete disposable repos/artifacts after verification. Do not commit generated files.

## Live evidence record template

```text
date:
adapter/runtime:
version/probe fingerprint:
auth type (no secret values):
model:
test prompt id:
result: pass/fail/blocked
stream events observed:
usage/cost/quota observed:
cancellation observed:
errors:
redaction review completed: yes/no
notes:
```
