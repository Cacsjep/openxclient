---
title: Models for the assistant
description: Which models work with the AI assistant of OpenXClient, the local models the community offers, and how to add yours to the list.
---

Claude, and any server that speaks the OpenAI chat API with tools, works for the [AI assistant](../assistant/): a provider in
the cloud, or a model on your own computer or network. The [settings](../assistant/#set-it-up) have presets for
Claude, OpenAI, Ollama, LM Studio and llama.cpp.

## How large a local model

- The model needs a context of **32,000 tokens**. Many runtimes start with far less (Ollama, for one): raise it,
  or the assistant answers as if it had no tools.
- It has to be a model trained for tool calls.
- Bigger is not always better: what counts is how well a model calls tools, and how fast.

### What was tried

One local setup has been measured, with OpenXClient newer than 1.7.0: **qwen3.5:4b** on **Ollama** with the
context set to 32,000 tokens, on a graphics card of 16 GB.

| | |
| --- | --- |
| GPU memory | About 7.5 GB in use while it answers, so a card of 8 GB is the least |
| Time for an answer | Mostly 3 to 5 seconds; a few take longer than 14 seconds |
| What it does | It answers most questions about the system, shows and opens what you name, and prepares simple changes as cards |

It was tried on one system, with a set of about 470 questions of our own, and the same questions do not all
end the same way twice. Take it as what to expect, not as a promise for your system.

Where it is still weak:

- Asked about a thing that does not exist, it sometimes answers for another thing instead of saying so.
- It sometimes writes that a change was made when it only prepared the card. Nothing is changed until you press
  the card.
- When several things fit a name, it sometimes picks one without asking.
- A count can be wrong. Where it matters, open the page and look.

Other models, tried shortly on the same system:

| Model | GPU memory | What happened |
| --- | --- | --- |
| qwen3.5:9b | About 10 GB | Not better than the 4B, and slower |
| gemma4:12b | About 12 GB | A little better than the 4B on a short set of questions; not measured further |
| qwen3:8b | | Far too slow, and it did not answer |

Older versions of OpenXClient, 1.7.0 included, do clearly worse with small models.

### What was not tried

An estimate from what the assistant sends, not a measurement:

| Size (4-bit) | GPU memory | What to expect |
| --- | --- | --- |
| 14B | 10 to 12 GB | Should do at least what the 4B above does |
| 30B to 32B | 20 to 24 GB | Should do nearly all that is offered |

Without a GPU, a local model is too slow for a smart bar. A model made for OpenXClient may do with less: its
row below says what it needs.

## Local models from the community

| Model | By | Runs on | Get it | Tried with | Notes |
| --- | --- | --- | --- | --- | --- |
| None is listed yet. | | | | | |

**Runs on** is what the model needs: runtime, memory, and which GPU (its memory), or that none is needed. **Tried with** is the OpenXClient version and
what was tried: questions, show and go to.

Each is a project of its own, with its own repository, licence and installer: you install it beside OpenXClient
and add its address in the settings. These entries are made by their authors, not by the OpenXClient project:
they are not tested or endorsed by it.
What a model is sent is on [AI assistant](../assistant/#what-is-sent-to-the-model).

## Add yours

The [guide for models](https://github.com/Cacsjep/openxclient/blob/main/docs/assistant-models.md) says what
OpenXClient expects of a model and of its project (a public repository of its own, a permissive licence, an
installer in its releases, a short readme that points to OpenXClient), how to propose a tool that is missing,
and how to add a row here by a pull request. It is written to be handed to a coding assistant as it is.
