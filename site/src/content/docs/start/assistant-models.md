---
title: Models for the assistant
description: Which models work with the AI assistant of OpenXClient, the local models the community offers, and how to add yours to the list.
---

Claude, and any server that speaks the OpenAI chat API with tools, works for the [AI assistant](../assistant/): a provider in
the cloud, or a model on your own computer or network. The [settings](../assistant/#set-it-up) have presets for
Claude, OpenAI, Ollama, LM Studio and llama.cpp.

## How large a local model

An estimate, not a measurement: so far only Claude has been tried. It comes from what the assistant sends: about
4,000 tokens of tools before your question, and answers of tools that are often 5,000 to 15,000 tokens.

- The model needs a context of **16,000 tokens at least, better 32,000**. Many runtimes start with far less
  (Ollama, for one): raise it, or the assistant answers as if it had no tools.
- It has to be a model trained for tool calls.

| Size (4-bit) | GPU memory | What to expect |
| --- | --- | --- |
| up to 4B | 3 to 4 GB | Too small: wrong tools, invented answers. |
| 7B to 8B | 6 to 8 GB | Simple questions of one step. Not reliable beyond that. |
| 14B | 10 to 12 GB | The smallest that should be usable: most questions, simple changes. |
| 30B to 32B | 20 to 24 GB | Should do nearly all that is offered. |

Without a GPU, anything above 8B is too slow for a smart bar. A model made for OpenXClient may do with less: its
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
