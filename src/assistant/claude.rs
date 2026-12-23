//! Claude's own API, the Messages API, for an entry whose address has the host `api.anthropic.com` (5.10): the request
//! made of the talk as it is kept (the chat shape) and of the tools, and the reader of its stream. The loop, the client,
//! the limits and the lines to the page are those of `model.rs`.
//!
//! What is said here about the API is [D]: Anthropic's documentation (API overview, Messages, streaming, tool use,
//! prompt caching, stop reasons, preserved thinking), not executed.

use serde_json::{json, Value};

use super::model::{failed, Call, Fail, Reply, ARGUMENTS_AT_MOST, CALLS_AT_MOST, NOT_THE_API};

/// [D] The current `anthropic-version`. It takes no `temperature`, `top_p` or `top_k`; none is sent.
pub(super) const VERSION: &str = "2026-10-21";
/// [D] `max_tokens` is required, is a limit of one request and covers thinking and text; current models allow 64K or
/// more. 16 000 leaves room to think for an answer that is asked to be short.
const MAX_TOKENS: u32 = 16_000;
/// Blocks of one answer.
const BLOCKS_AT_MOST: usize = 200;

/// Whether an address is Claude's own API: the host and nothing that only holds it.
pub(super) fn speaks(address: &str) -> bool {
    // The tests have no way to that host: their stand-in is named by its path.
    if cfg!(test) && address.ends_with("/claude-stand-in/v1") {
        return true;
    }
    reqwest::Url::parse(address).ok().is_some_and(|u| u.host_str().is_some_and(|h| h.trim_end_matches('.').eq_ignore_ascii_case("api.anthropic.com")))
}

// ---------- the request

/// The tools of the chat shape (`assistant::as_openai`) as `{name, description, input_schema}`.
fn tools_of(chat: &Value) -> Vec<Value> {
    chat.as_array().into_iter().flatten().map(|t| json!({ "name": t["function"]["name"], "description": t["function"]["description"], "input_schema": t["function"]["parameters"] })).collect()
}

/// [D] An id and a tool's name hold only letters, digits, `_` and `-`; a talk that began with another model may not.
fn plain(text: &Value) -> String {
    let kept: String = text.as_str().unwrap_or("").chars().take(64).map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    if kept.is_empty() { "_".to_string() } else { kept }
}

/// The talk as messages. `natives`: the content of this turn's answers as Claude sent it, by the place of the answer in
/// the talk. [D] While a tool call is open its thinking blocks go back unchanged. Those of earlier turns are not kept by
/// the page, and leaving them out is allowed (the oldest may go, none in between).
fn messages(talk: &[Value], natives: &[(usize, Vec<Value>)]) -> Vec<Value> {
    let mut all: Vec<(&str, Vec<Value>)> = vec![];
    for (at, message) in talk.iter().enumerate() {
        let said = message["content"].as_str().filter(|c| !c.is_empty()).map(|c| json!({ "type": "text", "text": c }));
        let (role, content) = match message["role"].as_str() {
            Some("assistant") => {
                let content = match natives.iter().find(|(place, _)| *place == at) {
                    Some((_, native)) => native.clone(),
                    None => {
                        let calls = message["tool_calls"].as_array().into_iter().flatten().map(|c| {
                            let input = c["function"]["arguments"].as_str().and_then(|a| serde_json::from_str::<Value>(a).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
                            json!({ "type": "tool_use", "id": plain(&c["id"]), "name": plain(&c["function"]["name"]), "input": input })
                        });
                        said.into_iter().chain(calls).collect()
                    }
                };
                ("assistant", content)
            }
            Some("tool") => ("user", vec![json!({ "type": "tool_result", "tool_use_id": plain(&message["tool_call_id"]), "content": message["content"] })]),
            _ => ("user", said.into_iter().collect()),
        };
        if content.is_empty() {
            continue;
        }
        // [D] The results of one answer are one `user` message, before any text of it.
        match all.last_mut() {
            Some((last, blocks)) if *last == "user" && role == "user" => blocks.extend(content),
            _ => all.push((role, content)),
        }
    }
    all.into_iter().map(|(role, content)| json!({ "role": role, "content": content })).collect()
}

/// The body of a turn's request. [D] The cache holds `tools`, then `system`, up to the marked block: the time of the
/// turn comes behind the mark. Both blocks of `system` must be the same in every request of a turn, or thinking that is
/// sent back is refused. No `thinking` field: each model does what is its own way.
pub(super) fn request(model: &str, system: &str, time: &str, talk: &[Value], natives: &[(usize, Vec<Value>)], chat_tools: &Value) -> Value {
    json!({
        "model": model,
        "max_tokens": MAX_TOKENS,
        "system": [{ "type": "text", "text": system, "cache_control": { "type": "ephemeral" } }, { "type": "text", "text": time }],
        "messages": messages(talk, natives),
        "tools": tools_of(chat_tools),
        "stream": true,
    })
}

/// [D] Thinking is bound to `tools` and everything before it: once the tools of a turn change, all of it goes (leaving
/// all out is allowed, leaving one out in between is not).
pub(super) fn forget_thinking(natives: &mut [(usize, Vec<Value>)]) {
    for (_, content) in natives {
        content.retain(|b| !matches!(b["type"].as_str(), Some("thinking" | "redacted_thinking")));
    }
}

/// The request of the test of an entry.
pub(super) fn probe(model: &str, ask: &str, chat_tools: &Value) -> Value {
    json!({ "model": model, "max_tokens": MAX_TOKENS, "messages": [{ "role": "user", "content": ask }], "tools": tools_of(chat_tools), "stream": false })
}

/// Whether the whole answer of the test called a tool; None: it is no answer of this API.
pub(super) fn probed(answer: &Value) -> Option<bool> {
    answer["content"].as_array().map(|blocks| blocks.iter().any(|b| b["type"] == "tool_use"))
}

// ---------- the reader of the stream

fn too_large() -> Fail {
    failed("too large", "The answer of the assistant is too large.")
}

fn append(block: &mut Value, key: &str, piece: &Value) {
    let piece = piece.as_str().unwrap_or("");
    // Onto the text that is there: a copy of it for every piece would be quadratic.
    match &mut block[key] {
        Value::String(whole) => whole.push_str(piece),
        other => *other = Value::String(piece.to_string()),
    }
}

/// One event of the stream. Answers the text to say. `ping` and events that are not known are passed over [D].
pub(super) fn take(reply: &mut Reply, data: &Value) -> Result<String, Fail> {
    let index = data["index"].as_u64().and_then(|i| usize::try_from(i).ok());
    match data["type"].as_str() {
        Some("message_start") => reply.seen = true,
        Some("error") => return Err(failed("an error in the answer", "The assistant answered with an error.")),
        Some("content_block_start") => {
            let block = &data["content_block"];
            if index != Some(reply.native.len()) || !block.is_object() {
                return Err(failed("not the Messages API", NOT_THE_API));
            }
            if reply.native.len() >= BLOCKS_AT_MOST {
                return Err(too_large());
            }
            if block["type"] == "tool_use" {
                let fits = |v: &Value| v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 200);
                if !fits(&block["id"]) || !fits(&block["name"]) {
                    return Err(failed("not the Messages API", NOT_THE_API));
                }
                if reply.native.iter().filter(|b| b["type"] == "tool_use").count() >= CALLS_AT_MOST as usize {
                    return Err(too_large());
                }
                reply.partial.clear();
            }
            reply.native.push(block.clone());
        }
        Some("content_block_delta") => {
            let Some(block) = index.and_then(|i| reply.native.get_mut(i)) else { return Ok(String::new()) };
            let delta = &data["delta"];
            match delta["type"].as_str() {
                Some("text_delta") => {
                    append(block, "text", &delta["text"]);
                    let said = delta["text"].as_str().unwrap_or("").to_string();
                    reply.keep(&said)?;
                    return Ok(said);
                }
                Some("input_json_delta") => {
                    reply.partial.push_str(delta["partial_json"].as_str().unwrap_or(""));
                    if reply.partial.len() > ARGUMENTS_AT_MOST {
                        return Err(too_large());
                    }
                }
                Some("thinking_delta") => append(block, "thinking", &delta["thinking"]),
                Some("signature_delta") => append(block, "signature", &delta["signature"]),
                _ => {}
            }
        }
        Some("content_block_stop") => {
            let Some(block) = index.and_then(|i| reply.native.get_mut(i)).filter(|b| b["type"] == "tool_use") else { return Ok(String::new()) };
            let arguments = std::mem::take(&mut reply.partial);
            let text = |v: &Value| v.as_str().unwrap_or("").to_string();
            block["input"] = serde_json::from_str::<Value>(&arguments).ok().filter(Value::is_object).unwrap_or_else(|| json!({}));
            reply.calls.push(Call { index: None, id: text(&block["id"]), name: text(&block["name"]), arguments });
        }
        Some("message_delta") => {
            if let Some(why) = data["delta"]["stop_reason"].as_str() {
                reply.finished = true;
                reply.stop = why.to_string();
            }
        }
        _ => {}
    }
    Ok(String::new())
}

/// The end of a stream: what `stop_reason` means here. [D] Tools are run only when it is `tool_use`.
pub(super) fn finish(reply: &mut Reply) -> Result<(), Fail> {
    // An empty text block is refused when it is sent back.
    reply.native.retain(|b| b["type"] != "text" || b["text"].as_str().is_some_and(|t| !t.is_empty()));
    if !reply.finished {
        return Err(failed("broke off", "The answer of the assistant broke off."));
    }
    match reply.stop.as_str() {
        "tool_use" => return Ok(()),
        "end_turn" | "stop_sequence" => {}
        "max_tokens" | "model_context_window_exceeded" => reply.cut = true,
        "refusal" => return Err(failed("refused", "The assistant declined to answer this.")),
        _ => return Err(failed("an unknown stop reason", "The assistant stopped for a reason that is not known here.")),
    }
    reply.calls.clear();
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::http::{header, HeaderMap};
    use zeroize::Zeroizing;

    use super::*;
    use crate::api::assistants::Entry;
    use crate::assistant::model::{turn, Lines, Turn};
    use crate::assistant::{Asker, Inside};

    #[test]
    fn a_piece_of_a_block_goes_onto_the_text_that_is_there() {
        let mut text = String::with_capacity(64);
        text.push_str("ab");
        let held = text.as_ptr();
        let mut block = json!({});
        block["text"] = Value::String(text);
        append(&mut block, "text", &json!("cd"));
        assert_eq!((block["text"].as_str(), block["text"].as_str().map(str::as_ptr)), (Some("abcd"), Some(held)));
        append(&mut block, "thinking", &json!("x"));
        assert_eq!(block["thinking"], "x");
    }

    #[test]
    fn only_anthropics_host_is_claude() {
        assert!(speaks("https://api.anthropic.com/v1") && speaks("https://API.anthropic.com./v1"));
        for other in ["https://api.anthropic.com.example/v1", "https://vms.example/api.anthropic.com", "http://127.0.0.1:11434/v1", "no address"] {
            assert!(!speaks(other), "{other}");
        }
    }

    #[test]
    fn a_talk_becomes_messages_with_the_results_of_an_answer_in_one() {
        let talk = [
            json!({ "role": "user", "content": "q" }),
            json!({ "role": "assistant", "content": "", "tool_calls": [
                { "id": "toolu_1", "type": "function", "function": { "name": "camera_get", "arguments": "{\"id\":\"c1\"}" } },
                { "id": "call.2", "type": "function", "function": { "name": "things_find", "arguments": "no json" } },
            ] }),
            json!({ "role": "tool", "tool_call_id": "toolu_1", "content": "one" }),
            json!({ "role": "tool", "tool_call_id": "call.2", "content": "two" }),
            json!({ "role": "user", "content": "and now" }),
        ];
        assert_eq!(json!(messages(&talk, &[])), json!([
            { "role": "user", "content": [{ "type": "text", "text": "q" }] },
            { "role": "assistant", "content": [
                { "type": "tool_use", "id": "toolu_1", "name": "camera_get", "input": { "id": "c1" } },
                { "type": "tool_use", "id": "call_2", "name": "things_find", "input": {} },
            ] },
            { "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": "toolu_1", "content": "one" },
                { "type": "tool_result", "tool_use_id": "call_2", "content": "two" },
                { "type": "text", "text": "and now" },
            ] },
        ]));
        // The answer of this turn goes back as it came.
        let mut natives = vec![(1, vec![json!({ "type": "thinking", "thinking": "", "signature": "s" }), json!({ "type": "tool_use", "id": "toolu_1", "name": "camera_get", "input": {} })])];
        assert_eq!(messages(&talk, &natives)[1]["content"], json!(natives[0].1));
        forget_thinking(&mut natives);
        assert_eq!(natives[0].1.len(), 1);
    }

    /// Events as the documentation of the streaming shows them.
    fn stream(events: &[Value]) -> String {
        events.iter().map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap_or(""))).collect()
    }

    fn start() -> Value {
        json!({ "type": "message_start", "message": { "role": "assistant", "content": [], "stop_reason": null } })
    }

    fn block(index: u64, block: Value, deltas: &[Value]) -> Vec<Value> {
        let mut all = vec![json!({ "type": "content_block_start", "index": index, "content_block": block })];
        all.extend(deltas.iter().map(|d| json!({ "type": "content_block_delta", "index": index, "delta": d })));
        all.push(json!({ "type": "content_block_stop", "index": index }));
        all
    }

    fn end(why: &str) -> [Value; 2] {
        [json!({ "type": "message_delta", "delta": { "stop_reason": why, "stop_sequence": null } }), json!({ "type": "message_stop" })]
    }

    fn thinking(signature: &str) -> Vec<Value> {
        block(0, json!({ "type": "thinking", "thinking": "", "signature": "" }), &[json!({ "type": "signature_delta", "signature": signature })])
    }

    fn call(index: u64, id: &str, name: &str, pieces: &[&str]) -> Vec<Value> {
        let pieces: Vec<Value> = pieces.iter().map(|p| json!({ "type": "input_json_delta", "partial_json": p })).collect();
        block(index, json!({ "type": "tool_use", "id": id, "name": name, "input": {} }), &pieces)
    }

    fn said(index: u64, text: &str) -> Vec<Value> {
        block(index, json!({ "type": "text", "text": "" }), &[json!({ "type": "text_delta", "text": text })])
    }

    #[test]
    fn a_stream_cut_anywhere_gives_text_and_calls() {
        let mut events = vec![start(), json!({ "type": "ping" })];
        events.extend(said(0, "Let me look ✓"));
        events.extend(call(1, "toolu_1", "camera_get", &["", "{\"id\":", " \"Tür\"}"]));
        events.extend(end("tool_use"));
        let bytes = stream(&events).into_bytes();
        for size in [1, 2, 3, 7, 64, bytes.len()] {
            let (mut lines, mut reply, mut text) = (Lines::default(), Reply::default(), String::new());
            for chunk in bytes.chunks(size) {
                for data in lines.push(chunk).ok().unwrap() {
                    text.push_str(&take(&mut reply, &serde_json::from_str(&data).unwrap()).ok().unwrap());
                }
            }
            assert!(finish(&mut reply).is_ok() && reply.seen, "pieces of {size}");
            assert_eq!((text.as_str(), reply.text.as_str()), ("Let me look ✓", "Let me look ✓"));
            assert_eq!(reply.calls.iter().map(|c| (c.id.as_str(), c.name.as_str(), c.arguments.as_str())).collect::<Vec<_>>(), [("toolu_1", "camera_get", "{\"id\": \"Tür\"}")]);
            assert_eq!(reply.native[1]["input"], json!({ "id": "Tür" }));
        }
    }

    #[test]
    fn an_error_and_an_unexpected_stop_end_with_our_sentence() {
        let mut reply = Reply::default();
        let theirs = json!({ "type": "error", "error": { "type": "overloaded_error", "message": "sk-secret" } });
        assert!(take(&mut reply, &theirs).is_err_and(|f| !f.sentence.contains("sk-") && !f.why.contains("sk-")));
        for (why, ok) in [("end_turn", true), ("max_tokens", true), ("refusal", false), ("pause_turn", false)] {
            let mut reply = Reply::default();
            for event in [vec![start()], call(0, "toolu_1", "camera_get", &["{}"]), end(why).to_vec()].concat() {
                assert!(take(&mut reply, &event).is_ok());
            }
            assert_eq!(finish(&mut reply).is_ok(), ok, "{why}");
            assert_eq!(reply.cut, why == "max_tokens");
            assert!(!ok || reply.calls.is_empty(), "no tool is run after {why}");
        }
        assert!(finish(&mut Reply::default()).is_err(), "a stream without its end");
    }

    /// A stand-in Claude: it opens an area, then calls a page tool, then answers.
    #[tokio::test]
    async fn a_turn_in_the_messages_shape() {
        let asked = Arc::new(Mutex::new(Vec::<Value>::new()));
        let kept = asked.clone();
        let model = axum::Router::new().route("/claude-stand-in/v1/messages", axum::routing::post(move |headers: HeaderMap, axum::Json(body): axum::Json<Value>| {
            let kept = kept.clone();
            async move {
                assert_eq!(headers["anthropic-version"], VERSION);
                assert_eq!(headers[header::AUTHORIZATION], "Bearer Model-Key-1");
                let mut kept = kept.lock().unwrap();
                kept.push(body);
                let mut events = vec![start()];
                match kept.len() {
                    1 => {
                        events.extend(thinking("first"));
                        events.extend(call(1, "toolu_1", "tools_open", &["{\"area\":\"devices\"}"]));
                        events.extend(end("tool_use"));
                    }
                    2 => {
                        events.extend(thinking("second"));
                        events.extend(call(1, "toolu_2", "page_live_show", &[""]));
                        events.extend(end("tool_use"));
                    }
                    _ => {
                        events.extend(said(0, "Shown."));
                        events.extend(end("end_turn"));
                    }
                }
                ([(header::CONTENT_TYPE, "text/event-stream")], stream(&events))
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, model).await });
        let entry = Entry { id: "e1".into(), name: "stand-in".into(), address: format!("http://{at}/claude-stand-in/v1"), model: "m".into(), key: Some(Zeroizing::new("Model-Key-1".into())), untrusted: false, outside: false };
        let (out, mut lines) = tokio::sync::mpsc::channel(64);
        let talk = vec![json!({ "role": "user", "content": "live again" })];
        turn(Turn { entry, inside: Inside(axum::Router::new()), asker: Asker { cookie: String::new(), rid: "turntest0002".into(), admin: false, changes: false }, owner: "S-tester".into(), user: "tester".into(), talk, include_disabled: false }, out).await;
        let mut all = vec![];
        while let Some(line) = lines.recv().await {
            all.push(line);
        }
        let kinds: Vec<&str> = all.iter().filter_map(|l| l.as_object().and_then(|o| o.keys().next()).map(String::as_str)).collect();
        assert_eq!(kinds, ["step", "page", "step", "say", "messages", "end"], "{all:?}");
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 3);
        assert_eq!(asked[0]["system"][0]["cache_control"]["type"], "ephemeral");
        assert_eq!(asked[0]["system"], asked[2]["system"]);
        assert_eq!(asked[0]["tools"][0]["name"], "tools_open");
        assert!(asked[0]["tools"][0]["input_schema"].is_object() && asked[0].get("temperature").is_none());
        // The tools changed after the first answer: its thinking is gone; that of the second goes back as it came.
        assert_eq!(asked[1]["messages"][1]["content"][0]["type"], "tool_use");
        assert_eq!(asked[1]["messages"][2]["content"][0]["tool_use_id"], "toolu_1");
        assert_eq!(asked[2]["messages"][1]["content"][0]["type"], "tool_use");
        assert_eq!(asked[2]["messages"][3]["content"][0], json!({ "type": "thinking", "thinking": "", "signature": "second" }));
    }
}
