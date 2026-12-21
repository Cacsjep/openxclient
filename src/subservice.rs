//! A sub service: a child process of this service that does what cannot be done here (2.10). Which one and what for is
//! no matter of this module; the first is `mip.rs`.
//!
//! They talk JSON-RPC 2.0 over stdin and stdout, one message a line: requests with an `id` and their answers, and
//! messages without an `id` that the child sends by itself. The message `log` becomes a line of our log; what comes on
//! stderr too. The child ends when its stdin ends; Windows ends it with this process (`win::Job`), so none stays behind.
//!
//! A child that breaks the rules (a line that is no message, or too long) or ends is given up as a whole: every open
//! request fails, and `Sub::next` says `None`. Starting it again is for its owner, who knows what it needs then.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use zeroize::Zeroizing;

use crate::log::Level;

/// What the messages look like. Raised when they change.
const PROTOCOL: u64 = 1;
const LINE_AT_MOST: usize = 4 * 1024 * 1024;
const OPEN_AT_MOST: usize = 64;
const HELLO_WITHIN: Duration = Duration::from_secs(20);
/// Of what a child says on stderr, the lines of one run that are warnings; the rest is detail.
const LOUD_AT_MOST: usize = 20;
const LOG_TEXT_AT_MOST: usize = 2000;
const NO_WINDOW: u32 = 0x0800_0000;
const ENDED: &str = "It ended.";
/// How long a killed one may take to be gone: while it is there Windows keeps its files, and an upgrade could not replace them.
const GONE_WITHIN: Duration = Duration::from_secs(1);

type Waiting = Arc<Mutex<Option<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>>;

/// Where a sub service lies: beside our own program, and nowhere else. A debug build takes what
/// `tools\build-services.ps1` made in the repository.
pub fn program(service: &str, file: &str) -> Option<PathBuf> {
    let beside = std::env::current_exe().ok()?.parent()?.join("services").join(service).join(file);
    if beside.is_file() {
        return Some(beside);
    }
    let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("services").join(service).join("dist").join(file);
    (cfg!(debug_assertions) && built.is_file()).then_some(built)
}

/// A running child. Dropped, it is killed.
pub struct Sub {
    part: &'static str,
    pid: u32,
    child: Child,
    stdin: Option<ChildStdin>,
    waiting: Waiting,
    count: AtomicU64,
    said: mpsc::Receiver<String>,
    _job: crate::win::Job,
    _readers: JoinSet<()>,
}

impl Sub {
    /// Starts it and asks who it is. `part`: the name its lines have in the log. `version`: the one it must have.
    pub async fn start(program: &Path, part: &'static str, version: &str) -> Result<Sub, String> {
        let mut command = Command::new(program);
        if let Some(folder) = program.parent() {
            command.current_dir(folder);
        }
        Sub::start_command(command, part, version).await
    }

    async fn start_command(mut command: Command, part: &'static str, version: &str) -> Result<Sub, String> {
        let job = crate::win::Job::new().map_err(|e| format!("Windows gave no job for it: {e}"))?;
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(NO_WINDOW).kill_on_drop(true);
        let mut child = command.spawn().map_err(|e| format!("It could not be started: {e}"))?;
        let (Some(stdin), Some(stdout), Some(stderr), Some(handle)) = (child.stdin.take(), child.stdout.take(), child.stderr.take(), child.raw_handle()) else {
            return Err("It ended at once.".into());
        };
        job.take(handle).map_err(|e| format!("It could not be bound to this service: {e}"))?;
        let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
        let (say, said) = mpsc::channel(64);
        let mut readers = JoinSet::new();
        readers.spawn(read(stdout, part, waiting.clone(), say));
        readers.spawn(read_errors(stderr, part));
        let mut sub = Sub { part, pid: child.id().unwrap_or(0), child, stdin: Some(stdin), waiting, count: AtomicU64::new(1), said, _job: job, _readers: readers };
        let hello = sub.ask("hello", json!({}), HELLO_WITHIN).await?;
        if hello["protocol"] != PROTOCOL || hello["version"] != version {
            return Err(format!("It is version {} and not {version}: the installation has to be repaired.", hello["version"].as_str().unwrap_or("unknown")));
        }
        crate::log::emit(Level::Info, part, &format!("sub service started pid={} version={version}", sub.pid));
        Ok(sub)
    }

    /// One request and its answer, or what it says went wrong.
    pub async fn ask(&mut self, method: &str, params: Value, within: Duration) -> Result<Value, String> {
        let id = self.count.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        {
            let mut waiting = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
            let waiting = waiting.as_mut().ok_or(ENDED)?;
            if waiting.len() >= OPEN_AT_MOST {
                return Err("Too many requests wait for it.".into());
            }
            waiting.insert(id, answer);
        }
        // It may carry a token: this copy is overwritten when done (tokio's buffer and the message itself are not).
        let line = Zeroizing::new(format!("{}\n", json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })));
        let stdin = self.stdin.as_mut().ok_or(ENDED)?;
        let asked = tokio::time::timeout(within, async {
            stdin.write_all(line.as_bytes()).await.map_err(|_| ENDED.to_string())?;
            stdin.flush().await.map_err(|_| ENDED.to_string())?;
            answered.await.unwrap_or_else(|_| Err(ENDED.into()))
        });
        let answer = asked.await.unwrap_or_else(|_| Err(format!("It did not answer within {} seconds.", within.as_secs())));
        if let Some(waiting) = self.waiting.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            waiting.remove(&id);
        }
        answer
    }

    /// The next message it sends by itself (its method); `None` when it has ended.
    pub async fn next(&mut self) -> Option<String> {
        self.said.recv().await
    }

    /// After `next` said `None`: how it ended, for the log. One that only broke the rules still runs and is ended now.
    pub async fn gone(mut self) -> String {
        match tokio::time::timeout(GONE_WITHIN, self.child.wait()).await {
            Ok(Ok(status)) => format!("pid={} exit={}", self.pid, status.code().map_or("unknown".into(), |c| c.to_string())),
            _ => {
                self.kill().await;
                format!("pid={} exit=killed", self.pid)
            }
        }
    }

    async fn kill(&mut self) {
        let _ = self.child.start_kill();
        let _ = tokio::time::timeout(GONE_WITHIN, self.child.wait()).await;
    }

    /// Lets it end by itself for as long as `wait`, then ends it.
    pub async fn stop(mut self, wait: Duration, why: &str) {
        drop(self.stdin.take());
        let ended = tokio::time::timeout(wait, self.child.wait()).await;
        let how = match ended {
            Ok(_) => "by itself",
            Err(_) => {
                self.kill().await;
                "killed"
            }
        };
        crate::log::emit(Level::Info, self.part, &format!("sub service ended pid={} how=\"{how}\" {}", self.pid, crate::log::kv("why", why)));
    }
}

/// One line of at most `LINE_AT_MOST` bytes; `None` at the end, an error for a longer one.
async fn line_of<R: AsyncRead + Unpin>(reader: &mut BufReader<R>, line: &mut Vec<u8>) -> Result<Option<()>, String> {
    line.clear();
    let n = reader.take(LINE_AT_MOST as u64 + 1).read_until(b'\n', line).await.map_err(|e| e.to_string())?;
    if n > LINE_AT_MOST {
        return Err("a line is too long".into());
    }
    Ok((n > 0).then_some(()))
}

async fn read<R: AsyncRead + Unpin>(stdout: R, part: &'static str, waiting: Waiting, say: mpsc::Sender<String>) {
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    let broken = loop {
        match line_of(&mut reader, &mut line).await {
            Ok(Some(())) => {}
            Ok(None) => break None,
            Err(e) => break Some(e),
        }
        let Ok(mut message) = serde_json::from_slice::<Value>(&line) else { break Some("a line is no message".into()) };
        if let Some(method) = message["method"].as_str() {
            if method == "log" {
                said_for_the_log(part, &message["params"]);
            } else {
                let _ = say.try_send(method.to_string()); // full: its owner has enough to do already
            }
            continue;
        }
        let answer = match message["error"]["message"].as_str() {
            Some(e) => Err(e.to_string()),
            None => Ok(message["result"].take()),
        };
        let asked = message["id"].as_u64().and_then(|id| waiting.lock().unwrap_or_else(|e| e.into_inner()).as_mut()?.remove(&id));
        if let Some(asked) = asked {
            let _ = asked.send(answer); // nobody waits any more: it came too late
        }
    };
    if let Some(why) = broken {
        crate::log::emit(Level::Warn, part, &format!("sub service given up {}", crate::log::kv("why", &why)));
    }
    // Every open request fails (its sender is dropped), and no new one is taken.
    waiting.lock().unwrap_or_else(|e| e.into_inner()).take();
}

fn said_for_the_log(part: &'static str, params: &Value) {
    let level = match params["level"].as_str() {
        Some("error") => Level::Error,
        Some("warn") => Level::Warn,
        Some("info") => Level::Info,
        _ => Level::Debug,
    };
    if crate::log::on(level, part) {
        crate::log::emit(level, part, &cut(params["text"].as_str().unwrap_or_default()));
    }
}

fn cut(text: &str) -> String {
    text.chars().take(LOG_TEXT_AT_MOST).collect()
}

async fn read_errors<R: AsyncRead + Unpin>(stderr: R, part: &'static str) {
    let mut reader = BufReader::new(stderr);
    let mut line = Vec::new();
    let mut lines = 0;
    while let Ok(Some(())) = line_of(&mut reader, &mut line).await {
        let text = String::from_utf8_lossy(&line);
        if text.trim().is_empty() {
            continue;
        }
        lines += 1;
        let level = if lines <= LOUD_AT_MOST { Level::Warn } else { Level::Debug };
        if crate::log::on(level, part) {
            crate::log::emit(level, part, &cut(&format!("printed {}", text.trim())));
        }
    }
    // A line without an end: it is read on, or the child would wait for us for ever.
    let _ = tokio::io::copy(&mut reader, &mut tokio::io::sink()).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELLO: &str = "set /p a=\r\necho {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocol\":1,\"version\":\"9.9.9\"}}\r\n";
    const SOON: Duration = Duration::from_secs(15);

    /// A sub service made of a batch file: it reads a line for each request; the requests are numbered from 1 (hello).
    async fn stand_in(part: &'static str, script: &str) -> (tempfolder::Folder, Result<Sub, String>) {
        let folder = tempfolder::Folder::new(part);
        let file = folder.0.join("stand-in.cmd");
        std::fs::write(&file, format!("@echo off\r\n{script}")).unwrap();
        let sub = Sub::start(&file, part, "9.9.9").await;
        (folder, sub)
    }

    mod tempfolder {
        pub struct Folder(pub std::path::PathBuf);
        impl Folder {
            pub fn new(name: &str) -> Folder {
                let path = std::env::temp_dir().join(format!("oxc-sub-{name}-{}", std::process::id()));
                std::fs::create_dir_all(&path).unwrap();
                Folder(path)
            }
        }
        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[tokio::test]
    async fn it_answers_tells_by_itself_writes_into_our_log_and_ends_with_its_input() {
        let (_folder, sub) = stand_in("subgood", &format!("{HELLO}set /p a=\r\necho {{\"method\":\"log\",\"params\":{{\"level\":\"warn\",\"text\":\"it has Bearer abc4SECRET9ghi here\"}}}}\r\necho printed by a library 1>&2\r\necho {{\"method\":\"online.changed\"}}\r\necho {{\"id\":2,\"result\":{{\"n\":5}}}}\r\nset /p a=\r\necho {{\"id\":3,\"error\":{{\"message\":\"no such thing\"}}}}\r\nset /p a=\r\n")).await;
        let mut sub = sub.unwrap();
        assert_eq!(sub.ask("two", json!({}), SOON).await, Ok(json!({ "n": 5 })));
        assert_eq!(sub.next().await.as_deref(), Some("online.changed"));
        assert_eq!(sub.ask("three", json!({}), SOON).await, Err("no such thing".into()));
        let started = std::time::Instant::now();
        sub.stop(SOON, "the test is over").await;
        assert!(started.elapsed() < SOON);
        let lines: Vec<String> = crate::log::seen().into_iter().filter(|l| l.contains("subgood")).collect();
        let has = |text: &str| lines.iter().any(|l| l.contains(text));
        assert!(has("it has Bearer ***") && !has("SECRET") && has("printed by a library") && has("how=\"by itself\"") && has("the test is over"), "{lines:#?}");
    }

    #[tokio::test]
    async fn another_version_is_not_used() {
        let (_folder, sub) = stand_in("subother", &HELLO.replace("9.9.9", "9.9.8")).await;
        assert_eq!(sub.err().as_deref(), Some("It is version 9.9.8 and not 9.9.9: the installation has to be repaired."));
    }

    #[tokio::test]
    async fn one_that_hangs_is_killed_with_what_it_started() {
        let (_folder, sub) = stand_in("subhangs", &format!("{HELLO}ping -n 60 127.0.0.1 >nul\r\n")).await;
        let mut sub = sub.unwrap();
        assert_eq!(sub.ask("two", json!({}), Duration::from_millis(300)).await, Err("It did not answer within 0 seconds.".into()));
        assert_eq!(sub.waiting.lock().unwrap().as_ref().map(HashMap::len), Some(0));
        let started = std::time::Instant::now();
        sub.stop(Duration::from_millis(200), "it hangs").await;
        assert!(started.elapsed() < SOON && crate::log::seen().iter().any(|l| l.contains("subhangs") && l.contains("how=\"killed\"")));
    }

    #[tokio::test]
    async fn one_that_breaks_the_rules_or_ends_fails_every_request() {
        for (part, last) in [("subbroken", "echo this is no message\r\nping -n 60 127.0.0.1 >nul\r\n"), ("subends", "exit 3\r\n")] {
            let (_folder, sub) = stand_in(part, &format!("{HELLO}set /p a=\r\n{last}")).await;
            let mut sub = sub.unwrap();
            assert_eq!(sub.ask("two", json!({}), SOON).await, Err(ENDED.into()), "{part}");
            assert_eq!(sub.next().await, None, "{part}");
            assert_eq!(sub.ask("three", json!({}), SOON).await, Err(ENDED.into()), "{part}");
            let pid = sub.pid;
            assert_eq!(sub.gone().await, format!("pid={pid} exit={}", if part == "subends" { "3" } else { "killed" }));
        }
    }

    #[tokio::test]
    async fn a_line_has_an_upper_end() {
        let long = vec![b'x'; LINE_AT_MOST + 10];
        assert!(line_of(&mut BufReader::new(&long[..]), &mut vec![]).await.is_err());
        let mut line = vec![];
        let mut two = BufReader::new(&b"a\nb"[..]);
        assert_eq!((line_of(&mut two, &mut line).await, line.clone()), (Ok(Some(())), b"a\n".to_vec()));
        assert_eq!((line_of(&mut two, &mut line).await, line.clone(), line_of(&mut two, &mut vec![]).await), (Ok(Some(())), b"b".to_vec(), Ok(None)));
    }
}
