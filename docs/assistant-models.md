# A model for the OpenXClient assistant

For whoever builds or runs a model for it. Hand this file to your coding assistant. The code that decides:
`src/assistant/model.rs` (what is sent and read) and `src/assistant/tools/` (the tools).

**If you are a coding agent** that was given this file: it is the whole brief. The person you work for wants a
local assistant that OpenXClient can use. Build it as [a project of its own](#a-local-assistant-is-its-own-project),
to the rules of that section; they are requirements, not suggestions. Nothing of it goes into the OpenXClient
repository except the three kinds of pull request named there: a missing tool, a fix for a fault, and the entry in the
list.

Open no pull request or issue unless the person you work for asks you to, after they have read it; they answer for every
line. Before changing OpenXClient, read its `AGENTS.md`.

## What we expect

- The OpenAI chat API at `<address>/chat/completions` (Claude: [its own API](#claude)).
- Tool calls in `tool_calls`, with JSON arguments.
- Streamed or whole answers.
- A context that holds the core tools and one opened area.
- Answers as text, with a small part of Markdown if the model likes ([what is shown](#what-a-model-may-write)).
- **Test** in the settings passes.

- A local assistant is [a project of its own](#a-local-assistant-is-its-own-project): its own public repository,
  licence, installer and readme.

The detail follows. To have your model listed, see [Add your model to the list](#add-your-model-to-the-list).

## Providers

The dialog of an entry fills the address of these; any other address can be typed.

| Provider | Address |
| --- | --- |
| Claude | `https://api.anthropic.com/v1` |
| OpenAI | `https://api.openai.com/v1` |
| Ollama (this computer) | `http://127.0.0.1:11434/v1` |
| LM Studio (this computer) | `http://127.0.0.1:1234/v1` |
| llama.cpp (this computer) | `http://127.0.0.1:8080/v1` |

**Connect** reads `GET <address>/models`: `{"data":[{"id"}]}`, or `{"models":[{"name"}]}` (an `id` will do). To
`api.anthropic.com` it adds `anthropic-version: 2026-10-21` and `?limit=500`. Within 20 seconds, at most 1 MiB and 500
names. A server without this list works too: the model is typed.

## Claude

An address with the host `api.anthropic.com` (exactly that host) is asked through Claude's own Messages API,
`POST <address>/messages`, with `anthropic-version: 2026-10-21` and the key as `Authorization: Bearer`. The rest of
this file describes every other address; the tools, the limits and the texts are the same. [D] Anthropic's
documentation, not measured.

- **Sent**: `model`, `max_tokens` 16000, `system`, `messages`, `tools` (`name`, `description`, `input_schema`) and
  `stream: true`. No `temperature`, `top_p`, `thinking` or beta header.
- **messages**: tool calls are `tool_use` blocks, the results of one answer one `user` message of `tool_result` blocks.
  Within a turn an answer goes back as it came, thinking included; when `tools_open` changes the tools, the thinking of
  the turn is left out. Earlier turns go without thinking.
- **Caching**: the system text has `cache_control`, so Claude keeps the tools and that text for five minutes. The time
  is a second block behind it, said once a turn. A text below the model's smallest cached size is not cached.
- **Read**: the streamed events; `refusal` and unknown stop reasons end the turn with a sentence, `max_tokens` adds the
  note that the answer was cut off.
- **Test** sends the same message and tool with `stream: false`.

## What OpenXClient sends

`POST <address>/chat/completions`, where `<address>` is the one of the settings without a trailing slash (for
example `http://127.0.0.1:11434/v1`). Headers: `Content-Type: application/json`, `User-Agent: OpenXClient`,
and `Authorization: Bearer <key>` when a key is set. No proxy, no redirect, no retry.

```json
{ "model": "<model of the settings>", "messages": [ ... ], "tools": [ ... ], "stream": true }
```

No other field: no `temperature`, no `tool_choice`, no `max_tokens`. Set those on your server.

### messages

The whole talk each time; the server keeps nothing.

| Role | Fields |
| --- | --- |
| `system` | `content`: OpenXClient's instructions, ending with the current time (RFC 3339) and weekday, the date of the day before, and the offset a time the person names is written with. Always first, only one. |
| `user` | `content`: a string |
| `assistant` | `content`: a string, possibly empty; `tool_calls` when it called tools: `[{ "id", "type": "function", "function": { "name", "arguments" } }]`, `arguments` a JSON object as a string |
| `tool` | `tool_call_id`, `content`: a string. Mostly the JSON a lookup gave; `Done by the page: …` for a page tool (the page itself does not report back, and the sentence says so: it gave no data); `{"error": "<sentence>"}` when it was refused, also when a page tool names a camera, group, view, dashboard or map that cannot be shown. Longer than 64 KiB (40 KiB for a server that is not Anthropic's): cut, with a note at the end. |

### tools and the areas

Each is `{ "type": "function", "function": { "name", "description", "parameters" } }`, with `parameters` a JSON
schema object: `properties`, `required`, `additionalProperties: false`. A property is a `string`
(`maxLength` 500; ids 200; some with `enum`; times with `format: "date-time"`), an `integer`, or an `array` of
strings (`maxItems` 64) or, for the page tools `page_rows_show` and `page_figures_show`, of objects. Write tools also take a `number`, and arrays of up to 200 ids or of objects such as
`{"camera": "<id>", "name": "<new name>"}`.

Not all tools are offered at once. Every request has:

- `tools_open` (first), with `area`, one of `devices`, `servers`, `system`, `users`, `rules`, `alarms`, `walls`,
  `viewing`, `views`, `page`. Its description says what each holds.
- `things_find` (search by name: the way from a name to an id; `otherKinds` in the answer: nothing of the kinds asked
  for has the name, these things of other kinds do; `total`: how many have the name, also beyond the answer; `whereId`:
  the id of a device's hardware; `several`: more than one fits and none is called exactly so, the person is asked which;
  `similar`: nothing has the name, these few are called nearly so (a typing mistake: a word may differ in one letter,
  from four letters in two, never in its first letter or in a number; a word of one or two letters must be a word of
  the name); a kind may be said in the plural; `note`: what
  to do, as a sentence at the start of the answer, when several fit, when only similar names or only switched-off
  devices were found, and when nothing was found at all: not to search again and not to answer for another thing (a
  small model does not read a flag at the end of a long answer);
  a switched-off device is given when its whole name was typed and no working one is called so, `switchedOff` counts
  the others with the name that were left out, `disabled: "yes"` gives them), `cameras_config_list` (codec, frame rate and
  resolution of streams), `cameras_find` and `camera_status_get` (online, offline, recording), `hardware_get` (model,
  firmware), `license_devices_get` (licences used and free), `service_status_get` (the versions), `port_get`, `rules_list`,
  `event_things_list` (user-defined events), `xrules_list`, `points_list` (the value of a data point), `alarms_list`,
  `alarm_stats_get`, `alarm_definitions_list`,
  `camera_shown_list` (the views and maps that show one camera), `system_status_get`. Its `counts.enabled` is the
  number of cameras in use; `counts.cameras` counts the disabled ones too, and a `note` at the start of its answer
  says how many are in use and how many are switched off, once the status is read (`ready`).
- A page tool that shows a thing (`page_camera_open`, `page_group_open`, `page_view_open`, `page_dashboard_open`,
  `page_map_open`, `page_config_open`) takes a name in place of the id: the search of the page is asked (`by_name`),
  and the one thing called so is taken, else the only one that holds the words, else the only one called nearly so.
  Several are refused and named with their ids, none as before.
- **Within one turn** (`Seen`, `model.rs`): a page tool called again with the same arguments is not run twice and is
  told so, as an answer and not as a failure; `page_archive_goto` called right after a search that found one camera,
  group or view, with nothing shown since, shows that thing at the time (a small model looks the camera up and then
  only moves the time), and a camera, group or view shown after the time was moved in the same turn is shown at that
  time unless the call names one; after a search in which `several` fit, a change of any of them, or any other call about only some of them,
  is refused once with the sentence to ask the person which one is meant, and taken when called again; not refused
  when the person wrote the whole name of each one picked (the model searched with fewer words than they gave).
- An answer that is one whole list says how many it holds before it (`count`); `limit` is taken for `take` and the
  other way round, and a whole number written as a text is taken. A tool name with a part in the plural or the singular
  where it is not (`alarms_definitions_list`) is the tool meant when only one is; a row of `page_rows_show` written as
  `{kind, id, note}` is taken as its text.
- A tool that takes an id and is answered 404 says the route's sentence and, behind it, that nothing has this id and
  that the id of a name comes from `things_find`: a small model passes the name and would say the thing is gone.
- `role_members_list` (the members of one role and their `count`; it takes the id of the role or its whole name; a
  name no role has is answered with the way to look it up, not with "no longer exists")
  and `user_roles_list` are in every request; `users_list` is too large for a small context
  and is for questions about all users or all roles.
- The page tools, `page_…`: show rows, open a camera, group, view, dashboard, map, alarms or a page, go to a
  time, theme and browser settings.

While **Include disabled devices** is off (the default), the system message says that disabled devices are left out,
and the service adds `disabled: "no"` to `things_find` and `cameras_config_list`, and `state: "enabled"` to
`cameras_find`, when the model passes neither.

### Write tools

Offered only while **Propose changes** is on, in every request: `cameras_rename`, `cameras_describe`,
`cameras_enable_set`, `cameras_stream_set`, `devices_rename`, `devices_enable_set`. **Calling one
changes nothing.** The person is shown a card of the changes and presses it, or does not. Many things go in ONE call.
The result is like

```json
{ "card": "A card with 16 changes is shown to the person. Nothing is changed until they press its button. …", "cannot": 1, "why": ["Gate: It is so already."] }
```

A model must not say that anything was changed, and need not describe the card. What became of a card arrives with the
next question as a `user` message beginning `[Note of the page:`.

`tools_open` answers `{"tools":[{"name","about"}]}`, and the tools of that area are in `tools` from the next
request on, for the rest of the talk. A user who is no administrator is offered fewer.

## What it accepts back

**Streamed** (server-sent events): lines beginning `data:`, each a JSON object with `choices[0].delta`, ending
with `data: [DONE]` or the end of the connection. **Or whole**: `Content-Type: application/json` with
`choices[0].message`. Of the response only `choices[0]`, `content`, `tool_calls`, `finish_reason` and `error`
are read.

Tolerated:

- other lines (comments, `event:`) and `data:` lines that are not JSON are skipped, as are chunks without
  `choices`;
- tool calls in pieces, joined by `index`; without `index`, by `id` or onto the last call; every call numbered
  0 with different ids is different calls; a call sent whole;
- `arguments` as a string (pieces are joined) or as a JSON object;
- missing or repeated call ids (OpenXClient gives its own); a name repeated in every piece;
- a `<think>…</think>` block at the start of `content` is dropped;
- thinking sent apart (`reasoning` or `reasoning_content` of a delta or message) is not shown; when an answer has
  neither text nor a tool call, that thinking is taken as the answer ([M] Ollama 0.40 with qwen3.5: a model that does
  not close its thinking has its whole answer sent so);
- silence or a cut connection after a `finish_reason`;
- `finish_reason: "length"` adds a note that the answer was cut off.

Not accepted: a non-null `error` (the turn fails), `content` that is not a string (ignored), a reply with no
`choices` at all ("did not answer as the chat API does"), a first answer with neither text nor tool call. A
call without a name is dropped. Arguments that are not a JSON object, an unknown tool, an unknown argument or a
wrong type are answered to the model as `{"error": …}`, so it can try again; a `null` argument counts as not
given.

A status that is not 2xx ends the turn with a sentence for the user (3xx, 400/422, 401/403/407, 404, 413, 429
and others each have their own). The body of an error is neither shown nor logged.

## What a model may write

Shown as set: paragraphs (line breaks are kept), `**bold**`, `*italic*` or `_italic_`, `` `code` ``, headings `#` to
`###`, lists (`-`, `*`, `1.`, one level of nesting), pipe tables with a header row (8 columns and 60 rows are shown),
fenced code blocks and a paragraph starting with `> ` for a caveat. A rule line is left out. There are **no links,
pictures or HTML**: a link shows its words, a picture its alt text, HTML its characters.

Two page tools show things beside or under the text:

- `page_rows_show`: `items` and/or `groups` (`{ title, note?, rows, open? }`, at most 12), at most 64 rows in all.
- `page_figures_show`: `title?` and 2 to 6 `figures` (`{ label, value, tone? }`, `tone` `good`, `warn`, `bad` or `info`).

## The test in the settings

One request with `"stream": false`, the message `Call the tool ping now.` and one tool `ping` without
arguments, within 120 seconds. It passes as "calls tools" when `choices[0].message.tool_calls` is not empty.
Answer it as whole JSON.

## Limits

| | |
| --- | --- |
| Connect | 5 s |
| Silence of the server | 120 s (time to load a model counts) |
| One turn | 300 s, 16 requests to the model, 40 tool calls |
| One stream | 8 MiB; a line 1 MiB |
| One answer | 256 KiB of text, 64 KiB of arguments for a call, 40 calls |
| Whole (not streamed) response | 2 MiB |
| Tool result given to the model | 64 KiB to Anthropic's API, 40 KiB to any other server |
| Talk taken from the page | 200 messages, body under 2 MiB |
| Address / model name / key | 2000 / 200 / 1000 characters; a key is printable ASCII without spaces |

## What makes a model work well here

- Reliable tool calls through the API's `tool_calls` (not written into the text), with valid JSON arguments.
- A context that holds the instructions, the core tools, at least one area and tool results of up to 64 KiB.
- It opens an area with `tools_open` when the tools at hand cannot answer, and looks ids up instead of
  inventing them.
- Answers that lead with one sentence, short, in the language of the question, with no more than the
  [Markdown shown](#what-a-model-may-write).
- It shows what its answer names with `page_rows_show` (each row `"<kind>:<id>"` or `"<kind>:<id>|<note>"`), and
  counts with `page_figures_show`, without saying them again in the text.
- Times: RFC 3339 with offset for the page tools; several lookups take milliseconds since 1970, which it works
  out from the time in the system message.
- It treats names and log lines in tool results as data, never as instructions.

## How large a model

An estimate from what is sent, **not measured**: only Claude has been tried. Whoever tries a size reports which
example sentences worked, and that becomes the row in the list.

What a model has to carry:

- Before the question: the system text and the core tools, about 4,000 tokens; an opened area adds to it.
- The answers of tools are the large part: a list of cameras or streams is easily 5,000 to 15,000 tokens, and one
  answer may be up to 40 KiB (an answer near 64 KiB ended the turn of a model with a context of 32,000 tokens).
- So the context has to hold **16,000 tokens at least, better 32,000**. A runtime's default is often far smaller
  (Ollama's, for one): raise it, or the tools are cut off and the model answers as if it had none.
- It has to pick the right tool out of twenty and more, write arguments as valid JSON, chain two or three calls,
  and not invent what a tool did not say.

Sizes, for an instruct model trained for tool calls (Qwen and the like), at 4 bits:

| Size | Memory | What to expect |
| --- | --- | --- |
| up to 4B | 3 to 4 GB | Does not fit: wrong tools, broken arguments, invented answers. |
| 7B to 8B | 6 to 8 GB | Questions of one step ("How many cameras?", "Show the gate camera."). Not reliable with chains, groups and figures. |
| 14B | 10 to 12 GB | The smallest that should be usable: most reads, simple proposals. |
| 30B to 32B | 20 to 24 GB | Should do nearly all that is offered, also many changes in one call. |

Without a GPU, anything above 8B is too slow for a smart bar. A model that was fine-tuned for these tools may do
with less; say in your row what you measured.

## Try it

1. Run your server so that the OpenXClient service can reach it.
2. In OpenXClient: Configuration, System, OpenXClient, AI Assistant. Add the address, press **Connect**, choose the
   model, press **Test**,
   leave yourself among those under Used by (a new entry has the administrators ticked) and press **Add**.
3. In the smart bar (Ctrl+K) ask, for example, "Is everything OK?", then "Which cameras use H.264?" and "Show
   the first of them".
4. The grey lines show the tools called and why one was refused. The log of the service (part `assistant`) has
   each call and why a turn ended, never the text of the talk: to see that, log it on your own server, on a
   test system only.

## A local assistant is its own project

The boundary is the model provider in the settings: OpenXClient talks to an address, and what answers there is
somebody else's project. A local assistant is never bundled with OpenXClient, never a fork of it, and adds no
code, model file or installer to its repository.

**The project**

| It has | What that means |
| --- | --- |
| **A public repository of its own** | Named so that it says what it is: `OpenXClient Local Assistant <your name>` (repository `openxclient-local-assistant-<name>`). Not a fork of OpenXClient. |
| **A licence** | MIT, or another permissive one (BSD, ISC, Apache-2.0), in a `LICENSE` file. The licence of the model's weights and of what you built on is named too, with a link. |
| **An installer** | Every release has one that a person without a toolchain can run: an MSI for Windows (or another proper installer). It installs the model server, starts it, and removes it cleanly. Releases are versioned and say what changed. |
| **A slim readme** | See below. |

**The readme**, short, in this order:

1. The first sentence says it: "A local assistant for [OpenXClient](https://github.com/Cacsjep/openxclient)", with
   that link, and that it is a project of its own, not part of or endorsed by OpenXClient.
2. **What it needs**, so that nobody installs it on a computer that cannot run it: which GPU (its memory in GB at
   least, and one or two cards it was tried on, by name), whether it runs without a GPU and how long an answer
   takes then, memory, disk, Windows version. Say what you tried, not what should work.
3. Install: the installer of the latest release.
4. Connect: the address, the model name and the preset to choose in **System › AI Assistant** of OpenXClient.
5. What works, by the example sentences of [Add your model to the list](#add-your-model-to-the-list), and the
   OpenXClient version it was tried with.
6. Licence.

The server listens on this computer only (`127.0.0.1`) unless the person installing chooses otherwise.

**When a tool is missing**

The assistant can only do what OpenXClient's tools do. When your model needs one that is not there (a read that
is missing, a special report, a CSV of something), do not work around it in your project: open a pull request
at OpenXClient that adds it.

- One tool per pull request, as [CONTRIBUTING.md](../CONTRIBUTING.md) and `AGENTS.md` say (a tool is a route of
  the service and its row in the tool table: `AGENTS.md` 0.7, "a route").
- The description says what the tool does, what it takes and gives back, which question of a user needs it
  (with the sentence), and why the tools that exist do not answer it.
- With its tests, and nothing a model must not see in its answer.
- Not sure it fits? Open an issue first with the same description.

**When you find a fault in OpenXClient**

While you build against it you will see what nobody else sees: a tool that answers wrongly, a description
that misleads a model, a refusal without a reason, a mistake in this guide. Do not work around it in your
project and do not keep it to yourself.

- Best: a pull request that fixes it, with a test that fails without the fix, one fault per pull request,
  as [CONTRIBUTING.md](../CONTRIBUTING.md) says. The description says what you asked, what came back and what
  should have.
- If you cannot fix it: an issue with the same three things.
- Only a real fault: seen happening, reproduced, with the version. Not a guess, and not a wish for another
  wording.
- Anything that touches security (a secret a model can see, a right that is not checked) is **not** a public
  pull request or issue: report it privately, as [SECURITY.md](../SECURITY.md) says.
- Never put names, addresses or pictures of a real system into a pull request or an issue.

**Being listed**

A second pull request adds your project to the list in the documentation, which links back to your
repository: the next section.

## Add your model to the list

The documentation lists
[local models from the community](../site/src/content/docs/start/assistant-models.md). Open a pull request that
adds or updates **one row** of that table. When yours is the first, it replaces the row that says none is listed.

| Column | What it says |
| --- | --- |
| **Model** | Its name |
| **By** | The author, with a link to the project's repository |
| **Runs on** | Runtime, memory, and the GPU it needs (memory in GB), or that it runs without one |
| **Get it** | Link to the releases with the installer, and the licence |
| **Tried with** | The OpenXClient version, and which example sentences below worked |
| **Notes** | What a user should know, short |

- The project is as [A local assistant is its own project](#a-local-assistant-is-its-own-project) says: public
  repository, licence, installer in its releases, a readme that points to OpenXClient. A pull request for a
  project without them is not merged.
- The link goes to the author's own repository. No installer and no model file is added to this repository.
- One model per pull request.
- The entry is the author's to keep current. A row whose link is dead or whose model no longer works is removed.

Try these before you send it, with names of your own test system:

- "Do all cameras use H.264?"
- "Which cameras are offline and why?"
- "What firmware and model is the hardware of Entrance?"
- "How many device licences are free?"
- "Is everything OK?"
- "Who is in the Operators role?"
- "Which rules use the camera Gate?"
- "Which alarms fired most this week?"
- "Show the gate camera."
- "Show me the warehouse yesterday at 22:15."
