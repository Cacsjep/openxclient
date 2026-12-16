//! A reason before recordings are opened. A user group of OpenXClient can ask its members for one
//! ("Ask for a reason before playback and export", `UserGroup::ask_reason`): who is a member of at
//! least one such group gives a reason before the Archive opens (also the recordings of an alarm)
//! and with every export. Decided here, never only in the page: the archive socket and the start
//! of an export are refused without a reason. The reason is written into the Activity entry of
//! the opening ("Archive opened", "Export created", "Export failed"), and so into the log of the
//! part `audit`.

use super::{AppState, Me};

/// A reason holds at most this many characters; more is cut.
pub const REASON_AT_MOST: usize = 500;
pub const ARCHIVE_FIRST: &str = "Give a reason for opening the recordings first.";
pub const EXPORT_FIRST: &str = "Give a reason for this export first.";

/// Whether this user must give a reason before recordings are opened: a member of a user group
/// that asks for one.
pub fn asked(app: &AppState, me: &Me) -> bool {
    let sid = &me.own.sid;
    app.store.groups().iter().any(|g| g.ask_reason && g.members.iter().any(|m| m.sid.eq_ignore_ascii_case(sid)))
}

/// The reason as it is kept: one line (line breaks become " | ", other control characters a
/// space), without spaces around it, at most `REASON_AT_MOST` characters. Nothing written is none.
pub fn given(text: Option<&str>) -> Option<String> {
    let text = text?.replace("\r\n", "\n");
    let line: String = text.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" | ").chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let line = line.trim();
    (!line.is_empty()).then(|| line.chars().take(REASON_AT_MOST).collect::<String>().trim_end().to_string())
}

/// What follows the detail of an Activity entry: `; reason: "…"`, or nothing.
pub fn because(reason: &str) -> String {
    if reason.is_empty() { String::new() } else { format!("; reason: \"{reason}\"") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_is_one_line_of_at_most_five_hundred_characters() {
        assert_eq!(given(None), None);
        assert_eq!(given(Some("  \n \r\n ")), None);
        assert_eq!(given(Some(" Theft at the gate\r\n\r\nticket 42\tlate ")).as_deref(), Some("Theft at the gate | ticket 42 late"));
        let long = "é".repeat(700);
        assert_eq!(given(Some(&long)).map(|r| r.chars().count()), Some(REASON_AT_MOST));
        assert_eq!(because(""), "");
        assert_eq!(because("x"), "; reason: \"x\"");
    }
}
