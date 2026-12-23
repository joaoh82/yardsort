//! A notice the phone may show. The host names a category and a stable event key. The server
//! chooses the words, and the phone opens the item. Answering, approving and installing stay
//! on the computer, so this message has no code and no action.

use serde::{Deserialize, Serialize};

/// How long a notice may wait to be delivered.
pub const NOTICE_TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// How many queued notices one phone is handed when it can be reached again.
pub const FLUSH_CAP: usize = 8;

/// What the notice is about. The wire name is camelCase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoticeCategory {
    Task,
    Review,
    Failure,
    DesktopUpdate,
    Workflow,
    /// An agent asked for something only a person can give it (a permission, so far), or
    /// finished a stretch of work that nobody has looked at.
    Agent,
    /// A device signed in to the account. The server says this one itself: no computer submits
    /// it, and only a phone that said it knows it is told ([`Self::since`]).
    Device,
}

/// Every notice Yardsort sends: a category and one of its kinds.
pub const NOTICES: &[(NoticeCategory, &str)] = &[
    (NoticeCategory::Task, "progress"),
    (NoticeCategory::Task, "complete"),
    (NoticeCategory::Review, "attention"),
    (NoticeCategory::Failure, "failed"),
    (NoticeCategory::DesktopUpdate, "available"),
    (NoticeCategory::Workflow, "question"),
    (NoticeCategory::Workflow, "approval"),
    (NoticeCategory::Agent, "approval"),
    (NoticeCategory::Agent, "finished"),
    (NoticeCategory::Device, DEVICE_JOINED),
];

/// The one kind of a [`NoticeCategory::Device`] notice.
pub const DEVICE_JOINED: &str = "joined";

impl NoticeCategory {
    /// The path segment of its deep link.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Review => "review",
            Self::Failure => "failure",
            Self::DesktopUpdate => "desktop-update",
            Self::Workflow => "workflow",
            Self::Agent => "agent",
            Self::Device => "device",
        }
    }

    /// The protocol minor a phone has to speak to be told of this category, 0 for any. An app
    /// from before a category cannot open its notice, and says something is wrong instead.
    pub fn since(self) -> u16 {
        match self {
            Self::Device => crate::ACCESS_MINOR,
            _ => 0,
        }
    }

    /// Whether a computer may submit it, rather than the server alone.
    pub fn from_a_computer(self) -> bool {
        self != Self::Device
    }

    /// The event key prefix this category uses.
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Task => "task:",
            Self::Review => "review:",
            Self::Failure => "failure:",
            Self::DesktopUpdate => "desktop-update:",
            Self::Workflow => "workflow:",
            Self::Agent => "agent:",
            Self::Device => "device:",
        }
    }

    /// Whether `kind` is one this category sends.
    pub fn allows(self, kind: &str) -> bool {
        NOTICES.contains(&(self, kind))
    }
}

/// What a host submits. A field this struct does not know is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NoticeSubmission {
    pub event_key: String,
    pub category: NoticeCategory,
    pub kind: String,
    /// The run a workflow notice is about. Absent for every other category, and omitted
    /// when an older server would refuse the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// The step that notice is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
    /// The workspace and the terminal an agent notice is about, as the computer's own ids.
    /// Absent for every other category, and omitted when an older server would refuse them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<String>,
}

/// Whether `key` may name an event of `category`. Upper case is refused, so a one-time code
/// cannot be hidden in the key.
pub fn valid_event_key(category: NoticeCategory, key: &str) -> bool {
    let Some(rest) = key.strip_prefix(category.prefix()) else {
        return false;
    };
    !rest.is_empty()
        && key.len() <= 200
        && key.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b':' | b'.' | b'_' | b'-')
        })
}

/// Which push service a phone's token belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PushPlatform {
    Apns,
    Fcm,
}

/// A phone registering the token the operating system gave it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PushRegistration {
    pub platform: PushPlatform,
    pub token: String,
    /// The protocol minor the app speaks: which notices it can open ([`NoticeCategory::since`]).
    /// Absent from an app from before minor 17, and left out to a server that would refuse it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minor: Option<u16>,
}

impl PushRegistration {
    /// A token the server can keep and hand to a provider. Empty, huge, or with spaces is refused.
    pub fn token_ok(&self) -> bool {
        let token = self.token.as_str();
        (1..=4096).contains(&token.len()) && token.bytes().all(|b| (0x21..=0x7e).contains(&b))
    }
}

/// What reaches the phone, per category, and a mute that covers all of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NotificationPreferences {
    pub muted: bool,
    pub task: bool,
    pub review: bool,
    pub failure: bool,
    pub desktop_update: bool,
    pub workflow: bool,
    /// Agents that need a person. Absent from an older phone, which does not know it: saving
    /// without it keeps what was stored. An older server never sends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<bool>,
    /// Agents that finished and were not looked at: the `agent` category's `finished` kind,
    /// with a switch of its own. Absent both ways as `agent` is, from a phone or a server
    /// from before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_finished: Option<bool>,
    /// A device that signed in to the account. Absent both ways as `agent` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<bool>,
}

impl Default for NotificationPreferences {
    fn default() -> Self {
        Self {
            muted: false,
            task: true,
            review: true,
            failure: true,
            desktop_update: true,
            workflow: true,
            agent: Some(true),
            agent_finished: Some(true),
            device: Some(true),
        }
    }
}

impl NotificationPreferences {
    /// Whether a notice of `category` and `kind` is delivered. One switch covers a category,
    /// but for an agent: one that needs a person and one that finished each have their own.
    pub fn allows(&self, category: NoticeCategory, kind: &str) -> bool {
        if self.muted {
            return false;
        }
        match category {
            NoticeCategory::Task => self.task,
            NoticeCategory::Review => self.review,
            NoticeCategory::Failure => self.failure,
            NoticeCategory::DesktopUpdate => self.desktop_update,
            NoticeCategory::Workflow => self.workflow,
            NoticeCategory::Agent if kind == "finished" => self.agent_finished.unwrap_or(true),
            NoticeCategory::Agent => self.agent.unwrap_or(true),
            NoticeCategory::Device => self.device.unwrap_or(true),
        }
    }
}

/// The server's answer when a host submits a notice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NoticeReceipt {
    pub id: String,
}

/// What the phone reads for one notice. The event key stays on the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NoticeView {
    pub id: String,
    pub category: NoticeCategory,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub deep_link: String,
    /// Set for a workflow notice, so the phone can open that decision. The deep link itself
    /// stays `yardsort://notice/{category}/{id}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
    /// Set for an agent notice, so the phone can open that terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<String>,
    /// The computer that submitted it, as the server knows that computer. A client cannot set this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
}

/// How many queued notices were handed to a push provider on this call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReachableReceipt {
    pub sent: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_category_sends_only_its_own_kinds() {
        for (category, kind) in NOTICES {
            assert!(category.allows(kind), "{category:?} {kind}");
        }
        assert!(NoticeCategory::Agent.allows("approval"));
        assert!(NoticeCategory::Agent.allows("finished"));
        assert!(!NoticeCategory::Agent.allows("question"));
        assert!(!NoticeCategory::Task.allows("finished"));
        assert!(!NoticeCategory::Workflow.allows(""));
    }

    #[test]
    fn a_phone_from_before_a_category_is_not_told_of_it() {
        let older: PushRegistration =
            serde_json::from_str(r#"{"platform":"apns","token":"abc"}"#).unwrap();
        assert_eq!(older.minor, None);
        // Not said, it is not sent: a server from before the field would refuse it.
        assert!(!serde_json::to_string(&older).unwrap().contains("minor"));
        assert_eq!(NoticeCategory::Device.since(), 17);
        assert_eq!(NoticeCategory::Agent.since(), 0);
        // Its words are the server's alone.
        for (category, _) in NOTICES {
            assert_eq!(
                category.from_a_computer(),
                *category != NoticeCategory::Device
            );
        }
    }

    #[test]
    fn an_agents_two_switches_are_each_their_own() {
        let all = NotificationPreferences::default();
        for (category, kind) in NOTICES {
            assert!(all.allows(*category, kind), "on from the start: {kind}");
        }
        let quiet = NotificationPreferences {
            agent_finished: Some(false),
            ..all.clone()
        };
        assert!(!quiet.allows(NoticeCategory::Agent, "finished"));
        assert!(quiet.allows(NoticeCategory::Agent, "approval"));
        let unasked = NotificationPreferences {
            agent: Some(false),
            ..all.clone()
        };
        assert!(unasked.allows(NoticeCategory::Agent, "finished"));
        assert!(!unasked.allows(NoticeCategory::Agent, "approval"));
        // Mute covers every one of them.
        let muted = NotificationPreferences { muted: true, ..all };
        for (category, kind) in NOTICES {
            assert!(!muted.allows(*category, kind));
        }
    }

    #[test]
    fn a_phone_or_a_server_from_before_a_switch_leaves_it_out() {
        let older: NotificationPreferences = serde_json::from_str(
            r#"{"muted":false,"task":true,"review":true,"failure":true,
                "desktopUpdate":true,"workflow":true,"agent":false}"#,
        )
        .unwrap();
        assert_eq!(older.agent, Some(false));
        assert_eq!(older.agent_finished, None);
        // Not said, it is on: what the server keeps decides, and it starts on.
        assert!(older.allows(NoticeCategory::Agent, "finished"));
        // And what is not known is not sent back, to one that would refuse the field.
        let said = serde_json::to_string(&older).unwrap();
        assert!(!said.contains("agentFinished"), "{said}");
        assert!(serde_json::to_string(&NotificationPreferences::default())
            .unwrap()
            .contains(r#""agentFinished":true"#));
        // A field nobody knows is refused, so a code cannot ride in on one.
        assert!(serde_json::from_str::<NotificationPreferences>(
            r#"{"muted":false,"task":true,"review":true,"failure":true,
                "desktopUpdate":true,"workflow":true,"code":"ABCD2345"}"#,
        )
        .is_err());
    }
}
