# Plan: support small-context AI models (8k and similar)

Status: plan only. Nothing here is implemented yet. Step 0 is done for
llama.cpp; Ollama and LM Studio are not tested yet.

## Goal

A user with a local or hosted model that has a small context window (for
example 8,192 tokens) can translate a full chapter with AI. Sagar must:

- know the real context window (detected, or entered by the user);
- fit app rules, book-wide instructions, current-run instructions, skills and
  chapter text into that window, with room left for the answer;
- send the chapter in several parts, never cutting user text or XHTML in the
  middle;
- notice when a server silently cuts a prompt, instead of accepting a bad
  translation;
- tell the user before the run what will be sent and what will be left out.

Large-window providers (CLI agents, hosted frontier models) keep today's
single-request path unchanged.

## What already exists (reuse, do not rebuild)

| Piece | Where | Reuse for |
|---|---|---|
| Resume from complete top-level elements | `continuation_parts` in `src-tauri/src/services/ai_translate.rs` | Splitting a chapter at top-level elements; resuming a failed part |
| Structure check | `check_skeleton` in `ai_translate.rs` | Validating each part |
| Text-node parts with a byte budget | `epub::selection::parts` and `reconstruct` | Fallback for one block that is too large |
| Budget halving with a 512 minimum | `storage::ai_selection::reduce_budget` | Same shrink-and-retry rule for chapter parts |
| Guidance precedence (current-run > book-wide > skills) | `build_book_translation_request_with_skills` | Priority order for trimming guidance |
| Provider wire formats | `services/custom_stream.rs` | Sending `max_tokens` / `num_ctx` |
| Migrations | `storage/migrations.rs` (latest is 18) | New columns from 19 onward |

Current limits that matter:

- book-wide and current-run instructions: 20,000 characters each;
- skills: 6 KB each, at most one language and one genre skill;
- Anthropic `max_tokens` is hard-coded to 8192;
- OpenAI-compatible requests send no `max_tokens` and no Ollama `num_ctx`.

## Step 0 — Test real servers (half a day, no product code)

Before writing code, confirm the APIs this plan depends on, using small
throwaway scripts in the scratchpad and recording findings in this doc.

1. **llama.cpp (`llama-server`)**
   - Start with `-c 8192`, then with `-c 8192 --parallel 2`.
   - Record `GET /props` → `default_generation_settings.n_ctx` in both cases
     (is it per slot?).
   - Record `GET /v1/models` → `meta.n_ctx_train`.
   - Record `POST /tokenize` request and response for an English and a
     Burmese sample.
   - Send a prompt larger than the window: record the HTTP status and error
     body, and the `usage.prompt_tokens` value on a normal request.
2. **Ollama**
   - Record `POST /api/show` → `model_info` keys for context length, and
     `parameters` when a Modelfile sets `num_ctx`.
   - Record `GET /api/ps` after a request with `options.num_ctx = 8192`.
   - Check whether the OpenAI-compatible endpoint (`/v1/chat/completions`)
     accepts `num_ctx`; if not, note that Sagar must call the native
     `/api/chat` for Ollama, or set the context another way.
   - Send an oversized prompt with the default context: confirm it is
     truncated without an error, and record `prompt_eval_count` /
     `usage.prompt_tokens`.
3. **LM Studio**
   - Record `/api/v0/models` (`loaded_context_length`, `max_context_length`)
     and `/api/v1/models` (`loaded_instances[].config.context_length`) with
     the model loaded and not loaded.
   - Send an oversized prompt: record the error.
4. **Token ratios**
   - With each server's tokenizer (llama.cpp `/tokenize`), measure tokens
     per character for one English chapter, one Burmese chapter, and the
     XHTML markup alone. These become the starting estimate constants.

**Done when:** each question above has a recorded answer in this doc, and
any change to the plan that the answers force is made.

### Step 0 findings (2026-12-05)

Tested: llama.cpp server (`llama serve`, build b12652) with
`tencent/Hy-MT3-1.8B-GGUF:Q4_K_M`. The user's server on port 9931 was only
read. A separate test server was started on port 9932 with
`-c 8192 -np 2`, then stopped. **Ollama and LM Studio are not installed on
this machine and are not tested yet.**

**Detection (llama.cpp)**

| Endpoint | 9931 (`-c` default, 4 slots) | 9932 (`-c 8192 -np 2`) | Meaning |
|---|---|---|---|
| `GET /props` → `default_generation_settings.n_ctx` | 262144 | **4096** | Per-request (per-slot) limit ✅ |
| `GET /props` → `total_slots` | 4 | 2 | |
| `GET /slots` → `[].n_ctx` | 262144 each | 4096 each | Same per-slot value |
| `GET /v1/models` → `data[0].meta.n_ctx` | 262144 | **4096** | Same per-slot value; usable by the generic probe |
| `GET /v1/models` → `data[0].meta.n_ctx_train` | 262144 | 262144 | Model maximum only ❌ |
| `GET /v1/models` → `owned_by` | `llamacpp` | `llamacpp` | Identifies llama.cpp |
| `/api/v0/models`, `/api/v1/models`, `/api/tags`, `/api/version` | 404 | — | Not LM Studio / Ollama |

So with `--parallel`, the server's `-c` value is divided between slots, and
`/props` already reports the divided value. **Use `/props` `n_ctx` (or
`/v1/models` `meta.n_ctx`), never `n_ctx_train`.**

**Token counting (`POST /tokenize`)**

| Sample | Characters | Tokens | Characters per token |
|---|---|---|---|
| English sentence | 44 | 10 | 4.4 |
| English XHTML paragraphs (with `<p id>`, `<em>`) | 944 | 238 | 4.0 |
| Burmese sentence | about 26 | 31 | about 0.8 |
| Burmese translated output | 1,081 | 1,204 | 0.9 |
| Markup only (`<p class="x">Hi</p>`) | 19 | 9 | 2.1 |

`/tokenize` works and is fast; `with_pieces` also works. The chat template
adds about 3 tokens plus the system prompt (the server's `prompt_tokens`
was 266 for 238 tokens of user text and a short system prompt).

**Expansion English → Burmese (this model)**

- 5 paragraphs: 238 input tokens → **1,204 output tokens (5.06×)**.
- This is much higher than the 3× assumed above. Use **5.0 for Burmese**
  as the starting value until the learned value replaces it.

**What happens at the limit**

| Case | Result |
|---|---|
| Prompt larger than the window (5,588 > 4,096) | **HTTP 400**, `type: "exceed_context_size_error"`, with `n_prompt_tokens` and `n_ctx`. Same for streaming. No silent cut. |
| Prompt fits, answer fills the rest of the window (1,937 + 2,159 = 4,096) | HTTP 200, `finish_reason: "length"`. Only 9 of 40 paragraphs translated. `max_tokens: 4096` did not cause an error; the answer is simply cut at the window. |
| Prompt and answer fit | `finish_reason: "stop"`; all 5 `<p>` and 5 `<em>` kept. |

So the output room is really `n_ctx − prompt tokens`, whatever
`max_tokens` says.

**Other**

- The model's chat template does include the system message, so app rules
  and guidance in `instructions` reach the model.
- Prompt caching works: a repeated prefix showed `cached_tokens: 627` of
  628. Keeping the fixed prefix byte-identical across parts (Step 4e) is
  worth doing.
- In one test with very repetitive input the model stopped early with
  `finish_reason: "stop"` after a short answer. The whole-chapter structure
  check must catch this (fewer elements than the source) and treat it as a
  failed part, not a finished one.

**Changes to the plan from these findings**

1. Step 3: Burmese expansion starts at **5.0**, not 3.0. For an 8k window
   this gives about 900 input tokens per part (roughly 15–20 paragraphs),
   so a typical chapter is about 8 parts.
2. Step 1b: for llama.cpp, read `/props` `n_ctx`; also accept
   `/v1/models` `meta.n_ctx` when `owned_by` is `llamacpp`.
3. Step 2c: for llama.cpp the cut-off check is a safety net only, because
   the server rejects oversized prompts. Map `exceed_context_size_error`
   to "make the part smaller and retry", using `n_prompt_tokens` and `n_ctx`
   from the error to size the retry.
4. Step 7: treat `finish_reason: "length"` and an answer with fewer
   elements than the part as a failed part (halve and retry).
5. Still to test: Ollama (silent truncation, `num_ctx` on the
   OpenAI-compatible route) and LM Studio. These need the servers installed.

## Step 1 — Context window setting and detection

**Status (2026-12-05): implemented, with these differences from the plan
below.**

- Done: migration 19 (one window per provider); `ProviderLimits::resolve`
  in `domain/ai.rs`; `services/ai_limits.rs` detection (llama.cpp, generic
  `/models`, LM Studio, Ollama, Gemini, built-in values for Anthropic and
  api.openai.com); `detect_ai_custom_limits` command; Context window and Max
  output fields, details rows, mismatch warning and Detect button in AI
  Settings; detection runs in the background after each save. Changing the
  base URL, model or format clears the detected value.
- Requests: Anthropic sends the user's or detected output limit, else 8192
  as before. OpenAI-compatible requests send `max_tokens` **only when the
  user sets Max output**, because hosted reasoning models reject or misread
  it and llama.cpp already stops at its window.
- Not yet: Ollama `num_ctx` on requests (Ollama not tested, and its
  OpenAI-compatible route may ignore it); re-detecting at the start of each
  translation run (moved to Step 3, where the window is first used for
  planning); interface strings for languages other than Burmese (they fall
  back to English).
- Checked live: detection against the user's llama.cpp server reports
  262,144 tokens. Opt-in test:
  `SAGAR_LIVE_OPENAI_BASE=http://127.0.0.1:9931/v1 cargo test --lib live_server -- --ignored --nocapture`

### 1a. Storage (migration 19)

Add columns to `ai_custom_providers`:

| Column | Type | Meaning |
|---|---|---|
| `context_window` | INTEGER NULL | User's own value; NULL means Auto |
| `max_output_tokens` | INTEGER NULL | User's own value; NULL means Auto |
| `detected_context` | INTEGER NULL | Last detected value |
| `detected_output` | INTEGER NULL | Last detected output limit |
| `detected_kind` | TEXT NULL | `runtime` (what the server runs with) or `model_max` |
| `detected_source` | TEXT NULL | `llama_cpp`, `ollama`, `lm_studio`, `vllm`, `openrouter`, `gemini`, `catalog` |
| `detected_at` | TEXT NULL | When it was checked |
| `token_ratio` | REAL NULL | Learned correction for the token estimate |

Add an `ai_model_limits` table instead if limits must differ per model on the
same provider. Decide in Step 0; the default assumption is one model per
provider, which matches the current `model` column.

Tests: migration from 18 keeps existing providers and secrets unchanged;
new columns default to NULL.

### 1b. Detection service (`services/ai_limits.rs`, new)

- `detect(secret) -> DetectedLimits` tries, with a 3-second timeout each and
  stopping at the first answer:
  1. llama.cpp `GET {root}/props`
  2. LM Studio `GET {root}/api/v0/models`, then `/api/v1/models`
  3. Ollama `POST {root}/api/show`
  4. Generic `GET {base}/models`: `max_model_len` (vLLM),
     `context_length` (OpenRouter), `inputTokenLimit` / `outputTokenLimit`
     (Gemini)
  5. Built-in catalog for known hosted models (OpenAI, Anthropic)
- `{root}` is the base URL with a trailing `/v1` removed. Only the user's own
  base URL is contacted. No book text is sent.
- Probes never follow redirects (match the existing client settings).
- Returns value, kind (`runtime` or `model_max`) and source.

Run detection:

- when a provider is saved or its model changes;
- when the user clicks **Detect**;
- at the start of each translation run for local servers (cheap, and the
  value can change when the user restarts the server).

### 1c. Which value to use (`effective_limits`)

1. The user's own value.
2. A detected `runtime` value.
3. For Ollama: the `num_ctx` Sagar will send (default 8192, and never above
   the model maximum).
4. A detected `model_max` value, capped at 8192 and marked unconfirmed.
5. Nothing known: 4096, and the UI asks the user to set a value.

Output limit: the user's value, else the detected value, else
`min(window / 2, 8192)`.

### 1d. Send the limits on every request (`custom_stream.rs`)

- Anthropic: replace the fixed `8192` with the planned output size.
- OpenAI-compatible: send `max_tokens` (and `max_completion_tokens` where
  the API expects it).
- Ollama: send `options.num_ctx` on every request (exact route depends on
  Step 0).
- Gemini: send `generationConfig.maxOutputTokens` if the API accepts it.

Tests: request-body tests in `custom_stream.rs` for each format, including
Ollama `num_ctx`.

### 1e. UI (`src/features/settings/AiSettingsDialog.tsx`)

- **Context window**: `Auto` or `Custom`, with presets 4k / 8k / 16k / 32k /
  128k, a number field, and a **Detect** button (icon plus label).
- Show the detected value and where it came from, for example
  "Auto — 8,192 (from llama.cpp server, checked today)".
- Mark `model_max` values: "Model maximum. The server may use less."
- Warn when the user's value is larger than the detected `runtime` value:
  "The server reports 4,096. Larger requests will be cut off."
- For Ollama, label the field "Context to request" and explain that larger
  values use more memory.
- **Max output tokens**: same Auto / Custom pattern.
- Add strings to every file in `src/lib/i18n/`.

**Done when:** a saved llama.cpp, Ollama and LM Studio provider shows the
right detected value; the user can override it; and every request carries
the planned output limit (and `num_ctx` for Ollama).

## Step 2 — Token counting and the prompt-cut check

### 2a. Token counter (`services/ai_tokens.rs`, new)

- `count(text, provider) -> TokenCount { tokens, exact }`.
- llama.cpp: call `POST /tokenize` (exact). Cache counts for fixed text
  (app rules, guidance) for the length of a run.
- Others: estimate by script, using Step 0's measured constants (for example
  Latin about 4 characters per token, Burmese about 1–1.5, markup measured
  separately), then multiply by the provider's learned `token_ratio`.

### 2b. Learn from real usage

- After each request, read the prompt tokens the server reports
  (`usage.prompt_tokens`, Ollama `prompt_eval_count`, Anthropic
  `usage.input_tokens`, Gemini `usageMetadata.promptTokenCount`).
- Update `token_ratio` as a moving average, clamped to 0.5–3.0 so one odd
  response cannot break the estimate.

### 2c. Detect a cut-off prompt

- If the reported prompt tokens are clearly below Sagar's count (for
  example under 85% of an exact count, or under 60% of an estimate), treat
  the request as cut off:
  - throw away its output;
  - show "The model received only part of the request. Sagar will send
    smaller parts.";
  - reduce the part size and retry once.
- Also treat as cut off: llama.cpp `truncated: true`, and context-overflow
  errors recorded in Step 0.

Tests: estimate accuracy on fixtures; ratio update and clamp; a mock server
that reports fewer prompt tokens than sent triggers the cut-off path.

**Done when:** an Ollama run with a too-small context fails clearly or
recovers, and never produces a silently incomplete proposal.

## Step 3 — Budget planner

`services/ai_budget.rs` (new), pure functions, no I/O:

```
usable      = window × 0.9
fixed       = app rules + current-run + book-wide (selected) + skills (selected)
per_part    = previous context (≤ 300 tokens) + this part's glossary lines
input_max   = (usable − fixed − per_part) / (1 + expansion)
input_max   = min(input_max, output_limit / expansion)
```

- `expansion` starts from a table keyed by target language (for example
  Burmese 5.0 (measured in Step 0), Thai 2.5, Chinese 1.5, default 2.0) and is updated from real
  output token counts.
- Rules:
  - `fixed` must be at most 35% of `usable`, otherwise trim guidance
    (Step 4) or block the run;
  - `input_max` must be at least 400 tokens, otherwise block the run with
    "Instructions and skills leave too little room for chapter text with
    this model. Shorten them or choose a larger model.";
  - if the whole chapter fits in one part, use today's single-request path.
- Output: `BudgetPlan { parts_estimate, input_max, guidance_plan, warnings }`.

Tests: the 8k worked example; maximum-size guidance blocks the run; a 128k
window gives one part; Burmese instructions are counted at Burmese cost.

## Step 4 — Fitting instructions and skills

### 4a. Short app rules

- Add `build_translation_request_compact` next to
  `build_translation_request`: the same rules (structure, attributes,
  escaping, output only, target language), with explanations removed.
  Target about 500–600 tokens.
- Used when the window is under 16k.
- Test: both versions contain every rule keyword in a checklist test, so the
  short one never silently loses a rule.

### 4b. Guidance plan, in priority order

| Order | Item | Small-window rule |
|---|---|---|
| 1 | App rules | Never removed (short version) |
| 2 | Current-run instructions | Never removed or cut; if they do not fit, block and ask the user to shorten them |
| 3 | Book-wide instructions | Use the small-model version (4d) if set; else split into lines: glossary lines only in parts that use the term, style lines always; else whole or left out |
| 4 | Language skill | Short version (4c) if present, else whole, else left out |
| 5 | Genre skill | Short version, else whole, else left out first |

- User-written text is never cut in the middle. Each item is sent whole, in
  its short version, or left out.
- Glossary line detection: lines shaped like `term → translation`,
  `term = translation`, `term: translation` or `term - translation`. A
  line goes into a part only if `term` appears in that part's source text
  (case-insensitive for Latin script, exact for others).
- The chosen plan is stored with the job, so Retry sends the same guidance.

### 4c. Short versions of skills (`services/skills.rs`)

- Support an optional `## Essentials` section in skill files. When present,
  small-window runs send only that section.
- Add `## Essentials` to the built-in skills.
- Show in the skill editor whether a skill has a short version.

### 4d. Small-model book instructions (migration 20)

- Add `projects.translation_instructions_short TEXT NULL`.
- Book Settings gets a field: "Short instructions for small models", with a
  note that it is used instead of the full instructions when the model's
  window is small.
- Optional later: a "Suggest a short version" button. Its result fills the
  field for the user to review and save; it is never applied automatically.

### 4e. Keep the prompt start identical

Order every part's request as: app rules → current-run → book-wide → skills
(identical bytes in every part), then the variable section (this part's
glossary lines, previous context, chapter text). Local servers can then reuse
cached prompt processing between parts.

Tests: the priority order is followed; glossary lines appear only in parts
with the term; Retry reproduces the same guidance; the fixed prefix is
byte-identical across parts.

## Step 5 — Splitting a chapter into parts

`epub/parts.rs` (new), pure functions:

1. Parse the chapter body (same wrapper as `continuation_parts`).
2. Walk top-level elements and group them into parts while the token count
   stays under `input_max`.
3. If one element is too big and is a container (`div`, `section`,
   `article`, `aside`, `blockquote`, `ol`, `ul`, `dl`, `table`, `tbody`,
   `tr`), go inside it and split its children. Rust keeps the container's
   start and end tags and puts them back around the translated children.
4. If one leaf block (a paragraph, heading or list item) is still too big,
   fall back to text-node parts for that block only, using
   `epub::selection::parts` and `reconstruct`, and record a warning:
   "This paragraph was translated in pieces; check its word order."
5. If even that cannot fit, mark the block "too large for this model",
   keep the source text in its place, and list it in the export review
   summary.

Each part records: its order, the source range, the container path (for
re-wrapping), and its element counts for the structure check.

Tests (fixtures in `tests/fixtures/`): nested `div`s; a long table; a long
list; one huge paragraph; Burmese text with combining marks at part
boundaries; footnotes and anchors spanning parts; joining all parts back
gives exactly the original body.

## Step 6 — Hide attributes before sending

`epub/attr_mask.rs` (new):

- Before sending a part, replace each element's attributes except `title`
  with a short key, for example `<a href="…" id="…" class="…">` →
  `<a data-k="7">`.
- After the answer, check the keys appear in the same order and each
  exactly once, then restore the original attributes.
- Remove `target` from `<a>` during restore (current rule).
- A missing, duplicated or moved key fails the structure check for that
  part.

Apply in all modes, not only small windows, if Step 0 shows no loss of
quality; it also protects hrefs and ids from model mistakes.

Tests: round-trip on fixtures with links, images, ids and epub:type;
a reordered or missing key is rejected.

## Step 7 — Running parts in order

**Partly done early (2026-12-05), after a user report that translation
stopped in the middle.** Hy-MT3 1.8B on a 262k llama.cpp server ends its
answer with `finish_reason: "stop"` after about 35–41 paragraphs, with
no error, and Sagar used to accept that as the finished proposal. Now:

- After each answer, `next_step` in `ai_translate.rs` compares the number
  of top-level sections with the source. A short answer keeps its complete
  sections whose tag matches the source position (`section_parts`, which
  ignores inline markup because this model drops `<em>` with Sagar's full
  instructions) and sends the rest with the same guidance. Up to 64 rounds,
  each must add a section.
- No progress: the run fails with "The model stopped before the end of the
  chapter: N of M sections are translated…" and keeps the text for Retry.
- An answer with every section is still accepted as-is, as before.
- Live check: a 60-paragraph chapter stopped after 41, continued, and
  finished with 60 of 60 (`live_chapter_translation_reaches_the_end`).
- Still open: Retry after such a failure uses the strict
  `continuation_parts`, so with dropped `<em>` it restarts from the
  beginning; splitting before the first request (Step 5) and output-limit
  (`finish_reason: "length"`) continuation are not done.

Extend `start_ai_translation`:

- If the plan has one part, keep the current path.
- Otherwise, for each part:
  1. build the request (fixed prefix + part glossary + previous context +
     masked part);
  2. send it with the planned output limit;
  3. run the cut-off check (Step 2c);
  4. unmask attributes, normalize, `check_skeleton` against the part;
  5. on an output-limit stop or structure failure: halve the part (same
     rule as `reduce_budget`, minimum about 400 tokens) and retry once;
  6. on success: add the part to the running proposal and use its last one
     or two translated paragraphs as the next part's previous context.
- Emit progress: "Part 3 of 7".
- Cancel stops between parts and keeps finished parts.
- On failure, the finished parts become `previous_output`, so the existing
  Retry continues from the first unfinished part.
- The final proposal is joined, checked against the whole chapter with
  `check_skeleton`, and shown for the user to accept. The backend still never
  writes the saved draft.
- Book batch translation (`src/features/translator/aiBatch.tsx`) uses the
  same path per chapter; `batch_delay_secs` still applies between chapters,
  not between parts.

Tests: a mock server that rejects any request above 8,192 tokens; a full
chapter fixture translated in parts passes the whole-chapter structure
check; cancel and retry resume from the right part.

## Step 8 — Translation dialog (`src/features/translator/AiGenerateDialog.tsx`)

Before the run, show the plan:

> 8k model · about 7 parts · Sent with every part: app rules, current-run
> instructions, book-wide instructions (style lines and 12 matching glossary
> terms), Myanmar skill (short version). Not sent: Fiction skill (too large
> for this model).

- Warnings: blocks too large for the model; paragraphs that will be
  translated in pieces; a context window that is not confirmed.
- During the run: "Part 3 of 7" and the reason for any retry.
- On a block: say what to do (shorten current-run instructions, add short
  instructions in Book Settings, or choose a larger model), with a button
  that opens Book Settings.
- Follow `Design.md`: icon plus label on buttons, X close button in the
  header, visible focus, readable disabled states, light and dark themes.

## Step 9 — Other AI features

- **Fix HTML** (`build_html_fix_request`): use the same splitting and
  budget, with no guidance.
- **Improve** (`build_improve_request`): same splitting; only current-run
  instructions.
- **Selection translation** (`ai_selection.rs`): start its byte budget
  from the token plan instead of the fixed 4096, and include the same
  guidance plan.
- **Chat** (`ai_chat.rs`): fill the window newest-first; leave out older
  turns that do not fit and show "Older messages were not sent".

## Step 10 — Checks and documentation

- `cd src-tauri && cargo fmt --check && cargo test`
- `bun run build`, and lint/tests if configured.
- Manual run with llama.cpp at 8k, Ollama at 8k and LM Studio at 8k on one
  English→Burmese chapter, plus a check of the Burmese output rendering.
- Check the dialog and settings at the minimum window size, light and dark,
  keyboard only.
- Update `docs/direct-api-connection-guide.md` with how to set the context
  window for each local server.

## Order and size

| Step | Depends on | Rough size |
|---|---|---|
| 0 Test real servers | — | 0.5 day |
| 1 Context window setting and detection | 0 | 2 days |
| 2 Token counting and cut-off check | 1 | 1.5 days |
| 3 Budget planner | 2 | 1 day |
| 4 Fitting instructions and skills | 3 | 2 days |
| 5 Splitting into parts | 3 | 2 days |
| 6 Hide attributes | 5 | 1 day |
| 7 Running parts in order | 4, 5 (6 optional) | 2 days |
| 8 Translation dialog | 7 | 1 day |
| 9 Other AI features | 7 | 2 days |
| 10 Checks and documentation | all | 1 day |

Steps 1–2 alone already fix the worst problem (Ollama cutting prompts with
no error). Steps 4 and 5 can be built in parallel after Step 3.

## Open questions

1. One context window per provider, or per model? (Default: per provider.)
2. Should attribute hiding (Step 6) apply to every provider, or only small
   windows? Decide after measuring quality in Step 0.
3. For one huge paragraph, is text-node fallback acceptable, or should Sagar
   always leave it for manual translation? Text-node pieces can break
   Burmese word order around inline formatting.
4. Is the 35% guidance cap and 400-token minimum right? Tune after Step 0.

---

# Plan: translation-model mode (Hy-MT3 and similar)

Status: plan only (2026-12-05). Builds on Steps 1–7 above.

## Why

Hy-MT3 ([model card](https://huggingface.co/tencent/Hy-MT3-1.8B)) is a small
model trained only for translation. It connects to Sagar today as an
OpenAI-compatible provider, but Sagar's prompt is written for large chat
models. The model card and tests on a local llama.cpp server show:

| Finding | Evidence |
|---|---|
| Short, single-purpose prompts work; long ones do not | Model card templates are one or two sentences; there is no default system prompt |
| Any guidance placed **before** the instruction makes it drop inline formatting | 10 paragraphs with `<em>`: short instruction 10/10 kept (system or user message, twice each); one glossary line before it 0/10; Sagar's full prompt 0 |
| Sampling settings do not change this | Card values (0.7 / 0.6 / 20 / 1.05) and server defaults gave the same results |
| Real context is 8,192, not what the server reports | Card: `max_context: 8192`; llama.cpp `/props` reports 262,144 from the GGUF file |
| One answer should stay under 4,096 tokens | Card `max_tokens: 4096`; 20 paragraphs hit `length` at 4,096; Burmese costs about 5× the English tokens |
| Glossary, style and context have their own formats | Card: `X translates to Y` lines; a short style phrase; a background-text block |
| Language names, not codes | Card: use full names ("Burmese"); Sagar currently sends "Burmese (my)" |

## Goal

A per-provider **Prompt style** setting. In **Translation model** mode, Sagar
sends a short prompt in the model's own format, in parts small enough for
its window and answer size, with only the guidance it can use, and tells the
user what was left out. **General AI model** (today's behaviour) stays the
default and is unchanged.

## T0 — Prompt tests (no product code)

Extend the scratch scripts used for Step 0. Each case runs twice on the user's
server with paragraphs that contain `<em>`, `<strong>`, `<a href>`, `id`,
`class`, a heading, a list and an image.

1. **Glossary placement:** before the instruction (known bad), after the
   instruction but before the text, after the text, in the system message.
2. **Style phrase:** the card's style template with "literary, formal"
   versus none: are tags still kept?
3. **Context block:** the previous source paragraph as background text,
   versus none: are tags kept, and is the background text ever translated
   into the answer?
4. **Part size:** 8, 12, 16 and 20 paragraphs: finish reason, output tokens,
   all paragraphs present, inline tags kept.
5. **Markup coverage:** which elements and attributes survive (links,
   images, `epub:type`, nested lists, tables).

**Done when:** each question has a recorded answer in this doc, giving the
exact prompt layout and the safe part size.

### T0 results (2026-12-05) — done

Setup: `tencent/Hy-MT3-1.8B-GGUF:Q8_0` on llama.cpp, the card's sampling
settings (0.7 / 0.6 / 20 / 1.05), `max_tokens` 4,096, two runs per case.
Two samples: **A**, 10 plain paragraphs, each with `<em>` and the name
"Mya"; **B**, 10 mixed blocks (heading, paragraphs, list, blockquote, note
reference, image, link, `span class`), 34 structure markers and 11 `id`s.
Scripts: `t0.py` in the session scratchpad (not in the repo).

**1. Glossary placement.** The glossary breaks tags only when it comes before
the instruction **and** its term appears in many paragraphs. The model
follows a glossary line only when it comes first, so no glossary *line* is
both followed and safe:

| Layout (sample A, term "Mya → မြ" in every paragraph) | `<em>` kept | Term used |
|---|---|---|
| Short instruction only | 10/10, 10/10 | — (left "Mya") |
| Card layout: glossary first | 0/10, 0/10 | yes |
| Card layout with the card's own instruction | 0/10, 0/10 | yes |
| Glossary in the system message | 0/10, 0/10 | made up "မြမ်" or ignored |
| Glossary after the text | 10/10, 10/10 | no ("မီယာ") |
| Glossary after the text, "use these exactly" | 0/10, 10/10 | no |
| Term inside the instruction sentence | 10/10, 10/10 | 1 of 2 runs ("မြီယာ") |
| Glossary first, term not in the text | 10/10, 10/10 | — |
| **Term replaced in the source text before sending** | **10/10, 10/10** | **yes, both runs** |

On sample B, a glossary placed between the instruction and the text was
copied into the answer ("ကြာဂိုဏ်း = Order of the Lotus"). The card's
"Personalization" layout (text first, tasks after) kept the fewest tags
(26–28 of 34).

**2. Style phrase.** It doesn't change tag keeping in any position (30–33 of
34, the same as no style), and **the model ignores it on XHTML**: asking for
"casual spoken Burmese" still gave formal written endings (12–13 "သည်"
against 1 "တယ်", the same as no style).

**3. Background (context) block.** The card's layout, with background text
first, once copied the background paragraph, untranslated, into the answer.
After the text or in the system message it did no harm, but no benefit was
measured. Not worth sending.

**4. Part size** (sample A paragraphs, about 54 source tokens each, short
prompt):

| Paragraphs | Source tokens | Output tokens | Finish | All paragraphs and tags |
|---|---|---|---|---|
| 8 | 433 | 1,908–1,976 | stop | yes |
| 12 | 650 | 2,699–2,912 | stop | yes |
| 16 | 867 | 3,693–3,770 | stop | yes (92% of the limit) |
| 20 | 1,084 | 4,096 | **length** | no, cut off at paragraph 18–19 |

English → Burmese output is **4.2–4.6×** the source tokens with this short
prompt. Safe input per request: 4,096 × 0.85 / 4.6 ≈ **750 source tokens**,
about 13 average paragraphs.

**5. Markup coverage.** Kept in every run: `id`s, `class`, headings, lists
(including nested `ol`), `blockquote`, `table` / `caption` / `th` / `td`,
`ruby` / `rt`, `abbr`, `br/`, `img` with `src`, note references with
`epub:type`, `href`s with fragments, and self-closing page-break `span`s.
`title` and `alt` values were translated (correct). Watch for: the ruby
base was translated while `rt` stayed English.
**Lost in every layout:** `em` / `strong` around a single word in a heading,
list item or quote (1–3 of 9 per run in sample B). The Burmese word merges
with the next one and the tag goes. No prompt fixed this, so the T7 loss
check is needed whatever the prompt.

**6. Card's "Structured Data" instruction against the short one.** No
better (31–33 of 34 against 31–33). Use the short instruction.

**Decisions for the steps below:**
- Prompt: short instruction, then the XHTML, in one user message. Nothing
  else is sent.
- Glossary: replace terms in the source **text nodes** before sending
  (T3 rewritten). No glossary lines.
- Style and skills: not sent in this mode; the dialog says so (T4 reduced).
- Background block: not sent (T5 changed).
- Part budget: 750 source tokens for a 4,096 answer (T5).
- T7 (loss check) is required, not optional.

## T1 — Prompt style setting (migration 20)

- Add `prompt_style TEXT NOT NULL DEFAULT 'general'` to
  `ai_custom_providers` (`general` | `translation_model`).
- Provider form: a **Prompt style** select with a one-line explanation of
  each option. Shown for the OpenAI-compatible format only.
- **Known translation models** (a small list in `ai_limits.rs`, matched on
  the model ID, starting with `hy-mt`): when such a model is saved or
  detected, suggest Translation model mode and set the known limits
  (context 8,192, output 4,096, source `catalog`).
- Limits: when the catalog value is smaller than the detected value, use
  the catalog value (the server reports the file's maximum, not what the
  model was trained to handle well). Show "8,192 tokens · known limit for
  Hy-MT3 (server reports 262,144)".
- Tests: migration keeps existing providers on `general`; catalog matching;
  `ProviderLimits::resolve` takes the smaller of catalog and detected.

**Status (2026-12-05): implemented.**
- Migration 20 adds `prompt_style` (CHECK `general` | `translation_model`).
  Saving `translation_model` with another format fails with
  `invalid_prompt_style`.
- `KNOWN_MODELS` in `domain/ai.rs`: Hy-MT (`hy-mt`, `hunyuan-mt`) →
  8,192 / 4,096. `list_known_ai_models` gives the list to the form, so the
  match rule stays in one place.
- `ProviderLimits::resolve` takes the known model: user value, then the
  smaller of detected runtime and known limit, then the known limit, then
  the old order. New fields `effective_source: "catalog"` and `known_model`.
- Form: **Prompt style** select (OpenAI-compatible only) with a hint for
  each choice. For a new provider it follows the model ID until the user
  picks a style; when editing, a known translation model on General shows a
  recommendation. Detail rows show the style and "8,192 tokens · known
  limit for Hy-MT (server reports 262,144)".
- The setting is saved but **has no effect on prompts until T2**.

## T2 — Short prompt builder

New `build_translation_model_request` in `ai_translate.rs`, used only in
Translation model mode, chosen in one place so every caller (chapter
translation, continuation, Retry) gets the same prompt:

- Instruction (tested in T0): "Translate the following XHTML from
  {source name} into {target name}. Keep every tag and attribute exactly.
  Output only the translated XHTML."
- Then the part's XHTML (glossary terms already replaced, T3), in the same
  user message. No system message, glossary lines, style or background
  block (T0 results 1–3).
- Book content stays in the input, never in the instructions (current rule).
- `prompt_language` gets a plain-name variant ("Burmese", not "Burmese (my)").
- Tests: the built prompt for a sample part (snapshot test); no guidance
  appears before the instruction; book text never appears in instructions.

**Status (2026-12-05): implemented.**
- `build_translation_model_request` sends the T0 instruction and the XHTML
  as one user message; `instructions` is empty, and the OpenAI-compatible
  request then has no system message.
- `ChapterPrompt` (in `ai_translate.rs`) builds every chapter request of a
  run (first request, automatic continuation, Retry) from the provider's
  prompt style.
- `plain_language` gives the English name only ("Shan", not "Shan ·
  ရှမ်း"), and `my` → "Burmese", as in the Hy-MT language list.
- In this mode book-wide and current-run instructions and skills are not
  sent yet; glossary terms come with T3.
- Not changed: selection translation (it sends JSON with context, a
  different prompt; open question 1), Improve and Fix HTML.
- Whole chapters are still sent in one request, with automatic
  continuation; part sizing is T5.
- Live check (Hy-MT3 1.8B Q8_0, 60 paragraphs each with `<em>`, opt-in
  `live_chapter_translation_reaches_the_end` with
  `SAGAR_LIVE_PROMPT_STYLE`):

  | Prompt style | Paragraphs | `<em>` kept | Rounds | Time |
  |---|---|---|---|---|
  | Translation model | 60 / 60 | **60 / 60** | 2 (stopped at 34) | 365 s |
  | General AI model | 60 / 60 | 26 / 60 | 2 (stopped at 34) | 354 s |

## T3 — Glossary from book instructions

- Parse book-wide and current-run instructions line by line for term pairs:
  `X → Y`, `X -> Y`, `X = Y`, `X: Y`, `X - Y`, `X translates to Y`.
- **Changed by T0:** glossary lines are either ignored or make the model
  drop tags. Instead, Rust replaces each source term with its target term
  in the part's **text nodes** before sending (namespace-aware XML,
  never inside tags or attribute values other than `title` / `alt`).
  Longest term first, whole-word for Latin script, case-insensitive for
  Latin script, exact otherwise.
- The replacement is only in the request. The stored source, the snapshot
  and the left pane are never changed (source immutability).
- Lines that are not term pairs are not sent in this mode. The dialog says
  so (T6).
- Tests: each pair format; replacement only in text nodes; longest match
  first; "Mya" doesn't match "Myanmar"; Burmese and Chinese terms; source
  snapshot unchanged.

**Status (2026-12-05): implemented** in `services/glossary.rs`.
- Pair formats: `X → Y` (also `->`, `=>`, `⇒`), `X translates to Y`, and,
  only when the two sides are in different scripts (so "Tone: formal" and
  "Use formal prose for dialogue." are not terms): `X = Y`, `X: Y`,
  `X - Y`, `Use Y for X`, `Translate X as Y`. List markers and quotes are
  stripped; current-run pairs replace book-wide pairs for the same term.
- Replacement copies every byte except text nodes, and skips `script`,
  `style`, comments, attributes and entities. If the markup can't be read,
  the text is sent unchanged. `title` and `alt` values are not replaced
  (rare; the model translates them).
- `ChapterPrompt::new` parses the terms once per run; every request of the
  run (continuation and Retry included) applies them. A status line says
  how many terms are used and that other instructions and skills are not
  sent.
- Live check (60 paragraphs, `Mya → မြ`): 60 / 60 paragraphs, 60 / 60
  `<em>`, the name written မြ in all 60 and never left in English (without
  the glossary the model wrote "မီယာ" or kept "Mya").

## T4 — Style phrase

**Changed by T0:** Hy-MT3 1.8B ignores a style phrase on XHTML, so this step
is **deferred**. In this mode skills and style are not sent, and the dialog
says so. Keep the design below for a later model that follows style.

- Skills get an optional frontmatter key `sagar-style`: a phrase of at most
  80 characters, such as "natural literary prose" or "wuxia: classical,
  martial tone". Add it to the built-in skills.
- Current-run instructions of at most 120 characters that are not term
  pairs are added to the style phrase. Longer text is not sent, and the
  dialog says so.
- Full skill bodies are never sent in this mode.
- Tests: frontmatter parsing and length limit; skills without the key send
  no style.

## T5 — Parts sized for the model

Uses plan Steps 3 and 5 (budget planner, element-boundary splitter):

```
input_max = min( output_limit / expansion,
                 (window − prompt) / (1 + expansion) )
```

For Hy-MT3 to Burmese (T0 result 4): expansion 4.6, 15% headroom →
4,096 × 0.85 / 4.6 ≈ **750 source tokens** per request. A single block
larger than that is sent alone; continuation handles the rest.

- Count tokens with llama.cpp `/tokenize` when available.
- Run parts in order (Step 7), keeping automatic continuation inside a part
  as a safety net.
- No background block (T0 result 3).
- Tests: a 60-paragraph fixture splits into parts under the budget; a mock
  server rejects any request over 8,192 tokens; the joined proposal has
  every paragraph.

**Status (2026-12-06): implemented for the Translation model style.**
- `part_budget(context, output, target)` = min(output × 0.85 / expansion,
  (context − 100) / (1 + expansion)), at least 200. Expansion 4.6 for
  Myanmar-script targets (measured), 2.0 for others (not measured yet).
  Hy-MT3 → Burmese: 756 source tokens.
- `estimate_tokens` counts 4 ASCII characters and 1 / 1.2 other characters
  per token (no `/tokenize` call: it works offline and for every server,
  and errs on the small side).
- `first_part` cuts before a top-level element, so every part is whole
  XHTML and the parts join back to the exact source. A single element
  larger than the budget goes alone; a chapter wrapped in one `<div>` is
  still sent whole (continuation then takes over).
- The run loop needed no new path: each request now holds the next part
  instead of all that remains, and the existing continuation step sends
  the next part. Status says "Translated 15 of 60 sections. Sending the
  next part…" for a planned part and keeps "The model stopped…" for an
  early stop. Retry splits what remains in the same way.
  `MAX_CONTINUE_ROUNDS` is now 1,024 (one round per part).
- General AI model providers are not split yet; their long prompt needs
  the budget planner of Step 3.
- Live check (Hy-MT3, model ID set so the 8,192 / 4,096 limits apply, 60
  paragraphs, glossary `Mya → မြ`): 4 parts of 15, no early stop, 60 / 60
  paragraphs, 60 / 60 `<em>`, 60 / 60 glossary names, 268 s (one request
  with continuation took 350–365 s).

## T6 — Translation dialog

Before the run:

> Translation model mode · about 4 parts · Glossary terms used in this
> chapter: 12. Not sent: other book instructions, skills and style (this
> model doesn't follow them).

- After the run, a loss check (T7) result appears if formatting was lost.
- Follows `Design.md`: icon plus label, readable states in light and dark.

**Status (2026-12-06): done.** A new command, `plan_ai_translation`, reads the
chapter, the provider and the run instructions; it sends nothing and saves
nothing. It returns an `AiRunPlan`: the prompt style, the number of parts
(the same `first_part` split the run uses), the section count, the glossary
terms read and those found in this chapter, and whether other instruction
lines or skills will be left out. In Whole chapter mode the dialog's
summary row shows, for the Translation model style, "Translation model ·
about 4 parts · glossary terms in this chapter: 12 of 15" and "Not sent:
instructions other than glossary terms, skills (translation models don’t
follow them)." The row updates 400 ms after the run instructions change.
The General style shows nothing new (one request, everything sent); its
plan belongs to Step 8. Errors are left to Generate. The loss warning after
the run is T7. Tests: `run_plan_counts_parts_terms_and_what_is_not_sent`,
`other_lines_and_used_terms_are_counted`. Not verified in the running app:
the user's only provider uses the General style, so the row would be empty.

## T7 — Formatting-loss check and Retry

- After a run in any mode, compare inline elements (`em`, `strong`, `a`,
  `sup`, `sub`, `span`, `ruby`) per paragraph between source and proposal.
  If any are missing, show "Italics or links were lost in N paragraphs" with
  the paragraph list before the user accepts. This applies the "loss-aware
  editing" rule in `AGENTS.md`; today the loss is silent.
- Retry in Translation model mode uses `section_parts` (tag-position
  matching), so a run where the model dropped `<em>` continues instead of
  restarting.
- Tests: the loss check counts per paragraph; Retry continues after
  dropped `<em>`.

**Status (2026-12-06): done.** `formatting_loss` in `ai_translate.rs`
compares `em strong i b u s small code a sup sub span ruby abbr img` per
top-level section (matched by position) between what was sent (the chapter,
or the Improve base) and the proposal, and adds `formattingLoss` (up to 20
section numbers, the count, the total and the element kinds) to the done
event. The dialog shows "Formatting was lost in N of M sections (…)"
above the proposal, and a proposal with a loss is never inserted or applied
on its own (empty-draft auto-insert, Improve auto-apply and background
insert all skip it). Retry in Translation model mode uses `section_parts`,
so a previous output that dropped `<em>` continues. Tests: loss counting,
no loss, Improve base, and `retry_keeps_sections_that_lost_italics_and_reports_the_loss`.
Not verified in the running app: the warning text itself (the test
chapter had no inline formatting to lose), dark theme and minimum size.

## T8 — Checks

- `cargo fmt --check`, `cargo test`, `bun run lint`, `bun run build`.
- Live opt-in test on the user's server: a 60-paragraph chapter in
  Translation model mode finishes with every paragraph, and inline tags are
  kept at the rate T0 measured.
- In the app: provider form, catalog suggestion, dialog summary, loss
  warning, light and dark.

**Status (2026-12-06): done, except dark theme and the minimum window
size.** Checks: `cargo fmt --check`, `cargo test` (350 library tests and
the integration tests), `bun run lint` (4 warnings that were already
there), `tsc` and `bun run build` pass. Live: 60 / 60 paragraphs and
60 / 60 `<em>` in 4 parts (T5). In the app, run against a copy of the
user's data folder so the real library was never touched:
- Provider form: typing the Hy-MT3 model ID switched Prompt style to
  Translation model; the saved row shows "8,192 tokens · known limit for
  Hy-MT (server reports 262,144)" and 4,096 output.
- Dialog summary: "Translation model · one request · glossary terms in
  this chapter: 3 of 3" on a short chapter, "about 6 parts · 1 of 3" on a
  65-section chapter, and the "Not sent: instructions other than glossary
  terms…" line after a non-term run instruction.
- Loss warning: the 6-part run (about 11 minutes) ended with "Formatting
  was lost in 1 of 66 sections (other formatting): 50." and the proposal
  waited for Insert.
Fixed during the check: part progress ("Translated 15 of 66 sections…")
only appeared inside the collapsed API request details; it now shows under
the running notice. `span` losses now read "styled text" rather than
"other formatting" (this EPUB marks italics as `span class="italic"`). The
elapsed time read "2selapsed"; a space was missing in both AI dialogs.
Not verified: dark theme and the minimum window size (the theme menu can't
be opened while the app is in the background); the window used was about
900 pt wide and nothing was clipped.

## Order

| Step | Depends on | Size |
|---|---|---|
| T0 Prompt tests | — | **done** |
| T1 Prompt style setting | — | **done** |
| T2 Short prompt builder | T0, T1 | **done** |
| T3 Glossary by term replacement | T2 | **done** |
| T4 Style phrase | — | deferred (model ignores it) |
| T5 Parts | T2, plan Steps 3 and 5 | **done** (Translation model style) |
| T6 Dialog | T3, T5 | **done** |
| T7 Loss check and Retry | — (useful in every mode) | **done** |
| T8 Checks | all | **done** (dark theme and minimum size not checked) |

T1 + T2 alone (with the 8,192 window entered by hand) fix most dropped
formatting: Sagar's full prompt keeps 0 of 10 italics, the short prompt
10 of 10 on plain paragraphs. Single-word italics in headings, lists and
quotes are still lost now and then whatever the prompt, so T7 should
follow soon after.

## Open questions

1. Should Translation model mode also apply to selection translation and
   chat, or only chapter translation and Fix HTML?
2. Is dropping non-glossary book instructions acceptable in this mode, or
   should the user be able to force them in (knowing formatting may be lost)?
3. Should the known-model list ship in the app, or should the user mark a
   provider as a translation model themselves (simpler, no list to maintain)?
