//! Provider transcript lookup, activity timestamps and visible message filtering.

mod tool_uses;
mod transcript;
pub use tool_uses::AgentToolUse;
pub use transcript::{AgentEvent, AgentTranscript};

use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;
use termloop_domain::{ResumeProvider, ResumeRef};
use termloop_platform::{
    BoundedHistoryFile, discover_bounded_history_files_cancellable,
    read_bounded_history_file_window, user_home_directory,
};

use crate::{AgentAccountContext, AgentHistoryPreviewRole};

const WINDOW_BYTES: usize = 4 * 1024 * 1024;
const HEAD_BYTES: usize = 256 * 1024;
const MESSAGE_BYTES: usize = 64 * 1024;

struct ConversationMessage {
    role: AgentHistoryPreviewRole,
    text: String,
}

fn provider_root(account: &AgentAccountContext) -> Option<std::path::PathBuf> {
    account
        .config_directory
        .clone()
        .or_else(|| user_home_directory().map(|home| home.join(format!(".{}", account.agent_id))))
}

/// The provider's own file of this conversation.
fn find_conversation(
    account: &AgentAccountContext,
    resume: &ResumeRef,
    cancellation: &AtomicBool,
) -> Option<BoundedHistoryFile> {
    let (provider, directories, depth) = match resume.provider {
        ResumeProvider::Codex => ("codex", &["sessions", "archived_sessions"][..], 5),
        ResumeProvider::Claude => ("claude", &["projects"][..], 3),
        _ => return None,
    };
    if !resume.validate() || account.agent_id != provider {
        return None;
    }
    let root = provider_root(account)?;
    let suffix = format!("{}.jsonl", resume.native_session_id);
    for directory in directories {
        let Ok(files) = discover_bounded_history_files_cancellable(
            &root.join(directory),
            "jsonl",
            depth,
            20_000,
            cancellation,
        ) else {
            continue;
        };
        for file in files {
            if cancellation.load(Ordering::Acquire) {
                return None;
            }
            let Some(name) = file.path().file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if name != suffix && !(provider == "codex" && name.ends_with(&format!("-{suffix}"))) {
                continue;
            }
            let Ok(window) = read_bounded_history_file_window(&file, None, HEAD_BYTES, 0) else {
                return None;
            };
            if identifies_conversation(&window.head, resume) {
                return Some(file);
            }
        }
    }
    None
}

/// When each conversation last recorded a user or assistant message, from the
/// provider's own timestamps. Claude rewrites a transcript when it merely
/// resumes, so the file's modification time says nothing. Each provider root is
/// walked once however many conversations it holds; an unknown time is `None`.
pub fn last_agent_conversation_activity(
    conversations: &[(AgentAccountContext, ResumeRef)],
    cancellation: &AtomicBool,
) -> Vec<Option<u64>> {
    let mut roots = std::collections::HashMap::new();
    conversations
        .iter()
        .map(|(account, resume)| {
            let (provider, directories, depth) = match resume.provider {
                ResumeProvider::Codex => ("codex", &["sessions", "archived_sessions"][..], 5),
                ResumeProvider::Claude => ("claude", &["projects"][..], 3),
                _ => return None,
            };
            if !resume.validate() || account.agent_id != provider {
                return None;
            }
            let root = account
                .config_directory
                .clone()
                .or_else(|| user_home_directory().map(|home| home.join(format!(".{provider}"))))?;
            let files = roots.entry(root.clone()).or_insert_with(|| {
                directories
                    .iter()
                    .flat_map(|directory| {
                        discover_bounded_history_files_cancellable(
                            &root.join(directory),
                            "jsonl",
                            depth,
                            20_000,
                            cancellation,
                        )
                        .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
            });
            let suffix = format!("{}.jsonl", resume.native_session_id);
            files
                .iter()
                .filter(|file| {
                    file.path()
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| {
                            name == suffix
                                || provider == "codex" && name.ends_with(&format!("-{suffix}"))
                        })
                })
                .find_map(|file| {
                    // Most transcripts end in a message; only one that ends in
                    // large records needs the wide window.
                    [256 * 1024, WINDOW_BYTES].into_iter().find_map(|limit| {
                        if cancellation.load(Ordering::Acquire) {
                            return None;
                        }
                        let window =
                            read_bounded_history_file_window(file, None, 256 * 1024, limit).ok()?;
                        identifies_conversation(&window.head, resume)
                            .then(|| last_message_epoch_ms(&window.bytes, resume))
                            .flatten()
                    })
                })
        })
        .collect()
}

fn last_message_epoch_ms(bytes: &[u8], resume: &ResumeRef) -> Option<u64> {
    bytes
        .rsplit(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .filter(|record| match resume.provider {
            ResumeProvider::Codex => {
                record.get("type").and_then(Value::as_str) == Some("response_item")
            }
            _ => is_main_claude_message(record, resume),
        })
        .find_map(|record| utc_timestamp_epoch_ms(record.get("timestamp")?.as_str()?))
}

/// Both providers stamp records as `YYYY-MM-DDTHH:MM:SS[.fff]Z`.
fn utc_timestamp_epoch_ms(value: &str) -> Option<u64> {
    let (date, time) = value.strip_suffix('Z')?.split_once('T')?;
    let mut date = date.splitn(3, '-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (date.next()??, date.next()??, date.next()??);
    let (time, fraction) = time.split_once('.').unwrap_or((time, ""));
    let mut time = time.splitn(3, ':').map(|part| part.parse::<i64>().ok());
    let (hour, minute, second) = (time.next()??, time.next()??, time.next()??);
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..24).contains(&hour)
        || !(0..60).contains(&minute)
        || !(0..=60).contains(&second)
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let millis = format!("{fraction:0<3}").get(..3)?.parse::<i64>().ok()?;
    // Days since 1970-01-01, counting years from March so a leap day ends one.
    let year = if month <= 2 { year - 1 } else { year };
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = 365 * year + year / 4 - year / 100 + year / 400 + day_of_year - 719_468;
    u64::try_from((((days * 24 + hour) * 60 + minute) * 60 + second) * 1000 + millis).ok()
}

/// Whether Claude can still find one conversation's transcript in an account
/// with its own provider root. Claude keeps each transcript directly below one
/// `projects/<folder>` entry, so this checks that exact file name in every
/// folder. `Some(false)` means every folder was checked and none holds it;
/// an ambient root, another provider, or any unreadable or oversized listing
/// stays unknown so a resume is never refused on incomplete evidence.
pub fn claude_conversation_transcript_exists(
    account: Option<&AgentAccountContext>,
    resume: &ResumeRef,
) -> Option<bool> {
    const MAX_PROJECT_FOLDERS: usize = 20_000;
    if resume.provider != ResumeProvider::Claude || !resume.validate() {
        return None;
    }
    let account = account.filter(|account| account.agent_id == "claude")?;
    let projects = account.config_directory.as_ref()?.join("projects");
    let entries = match std::fs::read_dir(&projects) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(false),
        Err(_) => return None,
    };
    let name = format!("{}.jsonl", resume.native_session_id);
    for (index, entry) in entries.enumerate() {
        if index >= MAX_PROJECT_FOLDERS {
            return None;
        }
        let entry = entry.ok()?;
        match std::fs::metadata(entry.path().join(&name)) {
            Ok(metadata) if metadata.is_file() => return Some(true),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => {}
            Err(_) => return None,
        }
    }
    Some(false)
}

/// Whether the transcript is certainly there for a run about to start in
/// `environment`, the server user's own provider root included. Anything that
/// cannot be told counts as gone: whoever asks has another way to start.
pub fn claude_conversation_is_kept(
    account: Option<&AgentAccountContext>,
    resume: &ResumeRef,
    environment: &termloop_platform::LaunchEnvironment,
) -> bool {
    let root = match account.and_then(|account| account.config_directory.clone()) {
        Some(root) => Some(root),
        None => environment
            .entries()
            .find(|(key, value)| *key == "CLAUDE_CONFIG_DIR" && !value.is_empty())
            .map(|(_, value)| std::path::PathBuf::from(value))
            .or_else(|| user_home_directory().map(|home| home.join(".claude"))),
    };
    let account = root.map(|root| AgentAccountContext {
        agent_id: "claude".into(),
        account_id: String::new(),
        name: String::new(),
        config_directory: Some(root),
    });
    claude_conversation_transcript_exists(account.as_ref(), resume) == Some(true)
}

fn identifies_conversation(bytes: &[u8], resume: &ResumeRef) -> bool {
    bytes
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .any(|record| match resume.provider {
            ResumeProvider::Codex => {
                record.get("type").and_then(Value::as_str) == Some("session_meta")
                    && record.pointer("/payload/id").and_then(Value::as_str)
                        == Some(&resume.native_session_id)
            }
            ResumeProvider::Claude => {
                record.get("sessionId").and_then(Value::as_str) == Some(&resume.native_session_id)
            }
            _ => false,
        })
}

/// Of the conversation itself, not of a helper or of the program.
fn is_main_claude_message(record: &Value, resume: &ResumeRef) -> bool {
    record.get("sessionId").and_then(Value::as_str) == Some(&resume.native_session_id)
        && record.get("isSidechain").and_then(Value::as_bool) != Some(true)
        && record.get("isMeta").and_then(Value::as_bool) != Some(true)
        && matches!(
            record.get("type").and_then(Value::as_str),
            Some("user" | "assistant")
        )
}

fn visible_message(record: &Value, resume: &ResumeRef) -> Option<ConversationMessage> {
    let message = match resume.provider {
        ResumeProvider::Codex => {
            // response_item is the recorded message; event_msg mirrors it and
            // would duplicate both user prompts and assistant answers.
            if record.get("type")?.as_str()? != "response_item" {
                return None;
            }
            let payload = record.get("payload")?;
            if payload.get("type")?.as_str()? != "message"
                || payload.get("channel").and_then(Value::as_str) == Some("analysis")
            {
                return None;
            }
            payload
        }
        ResumeProvider::Claude => {
            if !is_main_claude_message(record, resume) {
                return None;
            }
            record.get("message")?
        }
        _ => return None,
    };
    let role = match message
        .get("role")
        .and_then(Value::as_str)
        .or_else(|| record.get("type").and_then(Value::as_str))
    {
        Some("user") => AgentHistoryPreviewRole::User,
        Some("assistant") => AgentHistoryPreviewRole::Assistant,
        _ => return None,
    };
    let content = message.get("content")?;
    let text = if let Some(text) = content.as_str() {
        text.to_owned()
    } else {
        content
            .as_array()?
            .iter()
            .filter_map(|part| {
                matches!(
                    part.get("type").and_then(Value::as_str),
                    Some("text" | "input_text" | "output_text")
                )
                .then(|| part.get("text").and_then(Value::as_str))
                .flatten()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let text = text.trim();
    if role == AgentHistoryPreviewRole::User
        && [
            "<environment_context>",
            "# AGENTS.md instructions for ",
            "<permissions instructions>",
        ]
        .iter()
        .any(|prefix| text.starts_with(prefix))
    {
        return None;
    }
    let mut clean = String::new();
    for character in text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
    {
        if clean.len() + character.len_utf8() > MESSAGE_BYTES {
            break;
        }
        clean.push(character);
    }
    (!clean.trim().is_empty()).then_some(ConversationMessage { role, text: clean })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn resume(provider: ResumeProvider) -> ResumeRef {
        ResumeRef::for_provider(provider, "019f1dae-3bf3-73d1-b3c7-08ddbbd1f035".into()).unwrap()
    }

    fn codex(role: &str, text: &str) -> Value {
        json!({"type":"response_item","payload":{"type":"message","role":role,"content":[{"type":"output_text","text":text}]}})
    }

    #[test]
    fn claude_transcript_absence_is_reported_only_after_every_project_folder_is_checked() {
        let root = std::env::temp_dir().join(format!(
            "termloop-claude-transcript-{}",
            termloop_platform::generate_uuid_v4()
        ));
        let account = AgentAccountContext {
            agent_id: "claude".into(),
            account_id: "work".into(),
            name: "work".into(),
            config_directory: Some(root.clone()),
        };
        let resume = resume(ResumeProvider::Claude);
        assert_eq!(
            claude_conversation_transcript_exists(Some(&account), &resume),
            Some(false)
        );
        let project = root.join("projects/-Users-me-project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(root.join("projects/stray.json"), "{}").unwrap();
        std::fs::write(project.join("other.jsonl"), "{}\n").unwrap();
        assert_eq!(
            claude_conversation_transcript_exists(Some(&account), &resume),
            Some(false)
        );
        std::fs::write(
            project.join(format!("{}.jsonl", resume.native_session_id)),
            "{}\n",
        )
        .unwrap();
        assert_eq!(
            claude_conversation_transcript_exists(Some(&account), &resume),
            Some(true)
        );
        // The ambient root and other providers are never judged absent.
        assert_eq!(claude_conversation_transcript_exists(None, &resume), None);
        let ambient = AgentAccountContext {
            config_directory: None,
            ..account.clone()
        };
        assert_eq!(
            claude_conversation_transcript_exists(Some(&ambient), &resume),
            None
        );
        assert_eq!(
            claude_conversation_transcript_exists(
                Some(&account),
                &self::resume(ResumeProvider::Codex)
            ),
            None
        );
        // For a launch that has another way, only a certain yes counts, also
        // in the root the server user's own agent uses.
        let none = termloop_platform::LaunchEnvironment::isolated_process_baseline();
        let own = none.clone().with_explicit("CLAUDE_CONFIG_DIR", &root);
        assert!(claude_conversation_is_kept(Some(&account), &resume, &none));
        assert!(claude_conversation_is_kept(Some(&ambient), &resume, &own));
        std::fs::remove_file(project.join(format!("{}.jsonl", resume.native_session_id))).unwrap();
        assert!(!claude_conversation_is_kept(Some(&account), &resume, &none));
        assert!(!claude_conversation_is_kept(Some(&ambient), &resume, &own));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn filters_private_records_and_bounds_visible_text() {
        let resume = resume(ResumeProvider::Codex);
        let mut records = vec![
            codex("developer", "hidden"),
            codex("user", "<environment_context>private context"),
            json!({"type":"event_msg","payload":{"type":"agent_message","message":"duplicate"}}),
            json!({"type":"response_item","payload":{"type":"reasoning","text":"hidden"}}),
        ];
        records.push(codex("assistant", &"ş".repeat(MESSAGE_BYTES)));
        let visible = records
            .iter()
            .filter_map(|record| visible_message(record, &resume))
            .collect::<Vec<_>>();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].text.len(), MESSAGE_BYTES);
    }

    #[test]
    fn claude_ignores_tools_thinking_sidechains_and_other_conversations() {
        let resume = resume(ResumeProvider::Claude);
        let record = json!({"type":"assistant","sessionId":resume.native_session_id,"message":{"role":"assistant","content":[
            {"type":"thinking","text":"hidden"}, {"type":"tool_use","text":"hidden"}, {"type":"text","text":"Visible\nanswer"}]}});
        assert_eq!(
            visible_message(&record, &resume).unwrap().text,
            "Visible\nanswer"
        );
        for (key, value) in [
            ("isSidechain", json!(true)),
            ("isMeta", json!(true)),
            ("sessionId", json!("different")),
        ] {
            let mut excluded = record.clone();
            excluded[key] = value;
            assert!(visible_message(&excluded, &resume).is_none());
        }
    }

    #[test]
    fn utc_timestamps_become_epoch_milliseconds() {
        assert_eq!(utc_timestamp_epoch_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            utc_timestamp_epoch_ms("2024-02-29T12:00:00.5Z"),
            Some(1_709_208_000_500)
        );
        assert_eq!(
            utc_timestamp_epoch_ms("2026-12-22T14:06:05.492718Z"),
            Some(1_797_948_365_492)
        );
        for invalid in [
            "",
            "2026-12-22",
            "2026-13-01T00:00:00Z",
            "2026-12-22T14:06:05+01:00",
        ] {
            assert_eq!(utc_timestamp_epoch_ms(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn last_activity_is_the_newest_real_message_not_what_a_resume_appends() {
        let root = std::env::temp_dir().join(format!("termloop-activity-{}", uuid::Uuid::new_v4()));
        let used = resume(ResumeProvider::Claude);
        let mut absent = used.clone();
        absent.native_session_id = uuid::Uuid::new_v4().to_string();
        let account = AgentAccountContext {
            agent_id: "claude".into(),
            account_id: "work".into(),
            name: "Work".into(),
            config_directory: Some(root.clone()),
        };
        let folder = root.join("projects").join("repo");
        std::fs::create_dir_all(&folder).unwrap();
        let record = |kind: &str, timestamp: &str, extra: Value| {
            let mut record = json!({
                "type": kind, "sessionId": used.native_session_id, "timestamp": timestamp,
            });
            record
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            format!("{record}\n")
        };
        std::fs::write(
            folder.join(format!("{}.jsonl", used.native_session_id)),
            [
                record("user", "2026-12-20T10:00:00.000Z", json!({})),
                record("assistant", "2026-12-20T10:01:00.000Z", json!({})),
                record(
                    "assistant",
                    "2026-12-22T09:00:00.000Z",
                    json!({"isSidechain": true}),
                ),
                record("user", "2026-12-22T09:00:00.000Z", json!({"isMeta": true})),
                record("system", "2026-12-22T09:00:00.000Z", json!({})),
                // A large trailing record pushes the message out of the first window.
                record(
                    "system",
                    "2026-12-22T09:00:00.000Z",
                    json!({"content": "x".repeat(300 * 1024)}),
                ),
            ]
            .concat(),
        )
        .unwrap();
        let conversations = [(account.clone(), used), (account, absent)];
        assert_eq!(
            last_agent_conversation_activity(&conversations, &AtomicBool::new(false)),
            [utc_timestamp_epoch_ms("2026-12-20T10:01:00.000Z"), None]
        );
        assert_eq!(
            last_agent_conversation_activity(&conversations, &AtomicBool::new(true)),
            [None, None]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reads_the_exact_account_and_validates_native_identity_without_a_history_cache() {
        let root =
            std::env::temp_dir().join(format!("termloop-conversation-{}", uuid::Uuid::new_v4()));
        let resume = resume(ResumeProvider::Codex);
        let account = AgentAccountContext {
            agent_id: "codex".into(),
            account_id: "work".into(),
            name: "Work".into(),
            config_directory: Some(root.clone()),
        };
        std::fs::create_dir_all(root.join("sessions")).unwrap();
        let path = root
            .join("sessions")
            .join(format!("rollout-{}.jsonl", resume.native_session_id));
        let body = format!(
            "{}\n{}\n",
            json!({"type":"session_meta","payload":{"id":resume.native_session_id}}),
            codex("assistant", "Entire\nanswer")
        );
        std::fs::write(&path, body).unwrap();
        assert!(find_conversation(&account, &resume, &AtomicBool::new(false)).is_some());
        assert!(find_conversation(&account, &resume, &AtomicBool::new(true)).is_none());
        std::fs::write(
            &path,
            format!(
                "{}\n{}\n",
                json!({"type":"session_meta","payload":{"id":"wrong"}}),
                codex("assistant", "Do not expose")
            ),
        )
        .unwrap();
        assert!(find_conversation(&account, &resume, &AtomicBool::new(false)).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
