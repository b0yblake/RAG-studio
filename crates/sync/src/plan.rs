//! What to do with one approved file: a pure decision from the text here,
//! what was last agreed with the Hub, and how the Hub stands now.
//!
//! The rule behind all of it: a text is sent only where it continues what
//! this machine knows. Anything somebody did in between (a new published
//! version, a draft changed on the Web or from another machine) makes it a
//! conflict that a person resolves; nothing is merged or overwritten.

use serde::{Deserialize, Serialize};

use crate::git::Mark;
use crate::hub::{Draft, Standing, Target};

/// Our draft as the Hub last confirmed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftRef {
    pub id: String,
    pub etag: String,
}

/// The last point where this file and the Hub agreed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub document_id: String,
    /// The text both had.
    pub sha256: String,
    /// The published version it was, or was based on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The draft it was sent as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<DraftRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<Mark>,
}

/// What the person decided about a conflict. It holds for the text and the
/// published version they saw; when either changes it is asked again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub choice: Choice,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    /// Send the text here as a new draft beside whatever is there.
    SendMine,
    /// Leave the Hub as it is until the file changes again.
    KeepHub,
}

/// Where a file stands, for a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Not compared with the Hub yet, or about to be sent.
    Waiting,
    /// The Hub has this text as the person's draft; nobody published it.
    Drafted,
    /// The draft is being published right now.
    Publishing,
    /// This text is the published version.
    Published,
    /// The Hub has a newer text; the file here has not changed since.
    HubNewer,
    /// The draft was thrown away on the Web; the file has not changed since.
    DraftDropped,
    /// The person chose the Hub's text over the one here.
    KeptHub,
    /// Both sides changed.
    Conflict,
    /// The Hub does not take this file.
    Refused,
    /// Not in the folder any more. Nothing happens on the Hub.
    Missing,
    /// Still in the folder, but a rule excludes it now.
    LeftOut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Nothing to send; `Link` is the new point of agreement, if it moved.
    Rest(State, Option<Link>),
    Send(Target),
    /// A person has to decide; the reason is stable.
    Conflict(&'static str),
    Refused(&'static str),
}

/// `sha256` is the text here now.
pub fn decide(
    sha256: &str,
    link: Option<&Link>,
    decision: Option<&Decision>,
    hub: &Standing,
) -> Step {
    let (document_id, head, draft) = match hub {
        Standing::Withdrawn => return Step::Refused("document_withdrawn"),
        Standing::NotYours => return Step::Refused("not_yours"),
        Standing::Free => {
            return match link {
                None => Step::Send(Target::New),
                // Documents do not disappear; do not make a second one.
                Some(_) => Step::Refused("document_gone"),
            };
        }
        Standing::Document {
            document_id,
            head,
            draft,
        } => (document_id, head.as_ref(), draft.as_ref()),
    };
    let link = link.filter(|link| link.document_id == *document_id);
    let head_id = head.map(|head| head.revision_id.clone());
    let agreed = |draft: Option<&Draft>| Link {
        document_id: document_id.clone(),
        sha256: sha256.to_owned(),
        base: head_id.clone(),
        draft: draft.map(|draft| DraftRef {
            id: draft.id.clone(),
            etag: draft.etag.clone(),
        }),
        // Still the mark it was sent with, when it is the same draft.
        git: link
            .filter(|link| link.sha256 == sha256)
            .and_then(|link| link.git.clone()),
    };
    if draft.is_some_and(|draft| draft.state != "open") {
        // It ends as a new version or as an open draft again.
        return Step::Rest(State::Publishing, None);
    }
    let published = head.is_some_and(|head| head.sha256 == sha256);
    let unchanged = link.is_some_and(|link| link.sha256 == sha256);
    let step = match draft {
        Some(draft) => {
            let current = draft.base_revision_id == head_id;
            let ours = link
                .and_then(|link| link.draft.as_ref())
                .is_some_and(|ours| ours.id == draft.id && ours.etag == draft.etag);
            if draft.sha256 == sha256 && current {
                return Step::Rest(State::Drafted, Some(agreed(Some(draft))));
            }
            if published && !(ours && current) {
                // Someone's other draft lies beside it; it is not ours to touch.
                return Step::Rest(State::Published, Some(agreed(None)));
            }
            if ours && current {
                return Step::Send(Target::Save {
                    document_id: document_id.clone(),
                    draft_id: draft.id.clone(),
                    etag: draft.etag.clone(),
                });
            }
            if !current {
                Step::Conflict("base_changed")
            } else if unchanged {
                // Continued on the Web or on another machine.
                return Step::Rest(State::HubNewer, None);
            } else if link.is_some() {
                Step::Conflict("draft_changed")
            } else {
                Step::Conflict("draft_exists")
            }
        }
        None if published => return Step::Rest(State::Published, Some(agreed(None))),
        None => match link {
            Some(link) if unchanged => {
                let dropped = link.base == head_id && link.draft.is_some();
                let state = if dropped {
                    State::DraftDropped
                } else {
                    State::HubNewer
                };
                return Step::Rest(state, None);
            }
            // The head is what we knew, or exactly the text we sent.
            Some(link)
                if link.base == head_id || head.is_some_and(|head| head.sha256 == link.sha256) =>
            {
                return Step::Send(Target::Draft {
                    document_id: document_id.clone(),
                    base: head_id,
                });
            }
            Some(_) => Step::Conflict("base_changed"),
            None if head.is_none() => Step::Conflict("someone_elses_draft"),
            None => Step::Conflict("other_text"),
        },
    };
    let decided = decision
        .filter(|decision| decision.sha256 == sha256 && decision.head == head_id)
        .map(|decision| decision.choice);
    match decided {
        Some(Choice::SendMine) => Step::Send(Target::Draft {
            document_id: document_id.clone(),
            base: head_id,
        }),
        Some(Choice::KeepHub) => Step::Rest(State::KeptHub, None),
        None => step,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::Head;

    fn head(id: &str, sha: &str) -> Option<Head> {
        Some(Head {
            revision_id: id.into(),
            sha256: sha.into(),
        })
    }

    fn draft(id: &str, etag: &str, sha: &str, base: Option<&str>) -> Option<Draft> {
        Some(Draft {
            id: id.into(),
            etag: etag.into(),
            sha256: sha.into(),
            base_revision_id: base.map(str::to_owned),
            state: "open".into(),
        })
    }

    fn doc(head: Option<Head>, draft: Option<Draft>) -> Standing {
        Standing::Document {
            document_id: "D".into(),
            head,
            draft,
        }
    }

    fn link(sha: &str, base: Option<&str>, draft: Option<(&str, &str)>) -> Link {
        Link {
            document_id: "D".into(),
            sha256: sha.into(),
            base: base.map(str::to_owned),
            draft: draft.map(|(id, etag)| DraftRef {
                id: id.into(),
                etag: etag.into(),
            }),
            git: None,
        }
    }

    fn on_head(base: Option<&str>) -> Step {
        Step::Send(Target::Draft {
            document_id: "D".into(),
            base: base.map(str::to_owned),
        })
    }

    #[test]
    fn a_first_meeting_sends_only_to_a_free_path() {
        let first = |hub: &Standing| decide("L", None, None, hub);
        assert_eq!(first(&Standing::Free), Step::Send(Target::New));
        assert_eq!(
            first(&Standing::Withdrawn),
            Step::Refused("document_withdrawn")
        );
        assert_eq!(first(&Standing::NotYours), Step::Refused("not_yours"));
        // The same text already there is recognised, published or not.
        assert_eq!(
            first(&doc(head("r1", "L"), None)),
            Step::Rest(State::Published, Some(link("L", Some("r1"), None)))
        );
        assert_eq!(
            first(&doc(None, draft("x", "e", "L", None))),
            Step::Rest(State::Drafted, Some(link("L", None, Some(("x", "e")))))
        );
        // Another text is somebody's work.
        assert_eq!(
            first(&doc(head("r1", "O"), None)),
            Step::Conflict("other_text")
        );
        assert_eq!(
            first(&doc(None, None)),
            Step::Conflict("someone_elses_draft")
        );
        assert_eq!(
            first(&doc(None, draft("x", "e", "O", None))),
            Step::Conflict("draft_exists")
        );
    }

    #[test]
    fn a_change_continues_our_draft_or_starts_one_on_the_head_we_knew() {
        // Sent once, changed again.
        let sent = link("S", Some("r1"), Some(("x", "e1")));
        assert_eq!(
            decide(
                "L",
                Some(&sent),
                None,
                &doc(head("r1", "P"), draft("x", "e1", "S", Some("r1")))
            ),
            Step::Send(Target::Save {
                document_id: "D".into(),
                draft_id: "x".into(),
                etag: "e1".into()
            })
        );
        // Our draft was published as it was: the next change builds on it.
        assert_eq!(
            decide("L", Some(&sent), None, &doc(head("r2", "S"), None)),
            on_head(Some("r2"))
        );
        // It was thrown away: quiet until the file changes, then a new one.
        let dropped = doc(head("r1", "P"), None);
        assert_eq!(
            decide("S", Some(&sent), None, &dropped),
            Step::Rest(State::DraftDropped, None)
        );
        assert_eq!(
            decide("L", Some(&sent), None, &dropped),
            on_head(Some("r1"))
        );
        // The same for a document that was never published.
        let unpublished = link("S", None, Some(("x", "e1")));
        assert_eq!(
            decide("L", Some(&unpublished), None, &doc(None, None)),
            on_head(None)
        );
        // Changed back to the published text: our draft follows the file.
        assert!(matches!(
            decide(
                "P",
                Some(&sent),
                None,
                &doc(head("r1", "P"), draft("x", "e1", "S", Some("r1")))
            ),
            Step::Send(Target::Save { .. })
        ));
    }

    #[test]
    fn what_others_did_is_never_overwritten() {
        let sent = link("S", Some("r1"), Some(("x", "e1")));
        for (what, hub, reason) in [
            (
                "published by someone, our draft open",
                doc(head("r2", "O"), draft("x", "e1", "S", Some("r1"))),
                "base_changed",
            ),
            (
                "published by someone",
                doc(head("r2", "O"), None),
                "base_changed",
            ),
            (
                "our draft edited on the Web",
                doc(head("r1", "P"), draft("x", "e2", "W", Some("r1"))),
                "draft_changed",
            ),
            (
                "a draft from another machine",
                doc(head("r1", "P"), draft("y", "e9", "M", Some("r1"))),
                "draft_changed",
            ),
        ] {
            assert_eq!(
                decide("L", Some(&sent), None, &hub),
                Step::Conflict(reason),
                "{what}"
            );
        }
        // The file here did not change: then the Hub is simply ahead.
        for hub in [
            doc(head("r2", "O"), None),
            doc(head("r1", "P"), draft("x", "e2", "W", Some("r1"))),
        ] {
            assert_eq!(
                decide("S", Some(&sent), None, &hub),
                Step::Rest(State::HubNewer, None)
            );
        }
        // While it is being published nothing is sent.
        let mut publishing = draft("x", "e1", "S", Some("r1"));
        if let Some(draft) = &mut publishing {
            draft.state = "publishing".into();
        }
        assert_eq!(
            decide("L", Some(&sent), None, &doc(head("r1", "P"), publishing)),
            Step::Rest(State::Publishing, None)
        );
        // Nor when the document is not where it was.
        assert_eq!(
            decide("L", Some(&sent), None, &Standing::Free),
            Step::Refused("document_gone")
        );
        assert_eq!(
            decide("L", Some(&sent), None, &Standing::Withdrawn),
            Step::Refused("document_withdrawn")
        );
    }

    #[test]
    fn a_decision_holds_for_what_the_person_saw_and_no_longer() {
        let sent = link("S", Some("r1"), Some(("x", "e1")));
        let hub = doc(head("r2", "O"), draft("x", "e1", "S", Some("r1")));
        let decision = |choice| Decision {
            choice,
            sha256: "L".into(),
            head: Some("r2".into()),
        };
        // Never a save into the old draft: a new one beside it.
        assert_eq!(
            decide("L", Some(&sent), Some(&decision(Choice::SendMine)), &hub),
            on_head(Some("r2"))
        );
        assert_eq!(
            decide("L", Some(&sent), Some(&decision(Choice::KeepHub)), &hub),
            Step::Rest(State::KeptHub, None)
        );
        for choice in [Choice::SendMine, Choice::KeepHub] {
            // The file changed again, or the Hub did.
            assert_eq!(
                decide("L2", Some(&sent), Some(&decision(choice)), &hub),
                Step::Conflict("base_changed")
            );
            assert_eq!(
                decide(
                    "L",
                    Some(&sent),
                    Some(&decision(choice)),
                    &doc(head("r3", "O3"), None)
                ),
                Step::Conflict("base_changed")
            );
            // A decision does not open what the Hub refuses.
            assert_eq!(
                decide(
                    "L",
                    Some(&sent),
                    Some(&decision(choice)),
                    &Standing::NotYours
                ),
                Step::Refused("not_yours")
            );
        }
    }
}
