//! What each coding agent of a job said, thought, called, and was told, in the order it
//! happened: the conversation screen. Each tool call carries its own result. Only fact
//! ids are kept; the host reads every word from the log, so nothing here is shortened or
//! summarized, and a long session costs a few ids per record.

use std::collections::{BTreeMap, BTreeSet};

use crate::event::{Author, Event, RunPurpose};
use crate::fact::{Fact, FactBody};
use crate::ids::*;
use crate::source::{AgentWhat, Observation, SourceFamily};
use crate::views::Projection;

#[derive(Default, Debug)]
pub struct Conversation {
    /// Coding agents and imported sessions; a review or summary run's words are shown
    /// where their result is.
    agents: BTreeSet<RunId>,
    entries: BTreeMap<(UnixMillis, FactId), Entry>,
    /// Calls by run and id, so their result finds them.
    calls: BTreeMap<(RunId, ToolCallId), (UnixMillis, FactId)>,
    /// Results that came before their call, shown alone until it comes.
    early: BTreeMap<(RunId, ToolCallId), (UnixMillis, FactId)>,
    /// Runs whose named permission prompt has had no answer yet: a result, a stop, the
    /// end of the turn, a new prompt, or keys typed.
    asking: BTreeSet<RunId>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Entry {
    pub run: RunId,
    /// Part of a subagent's conversation.
    pub sidechain: bool,
    pub kind: EntryKind,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum EntryKind {
    Prompt,
    Reply,
    Thinking,
    /// `result` is the fact of the call's result, once there is one.
    ToolCall {
        result: Option<FactId>,
    },
    /// A result whose call argus has not seen.
    ToolResult,
    /// `named`: the hook said which call it asks about.
    Permission {
        named: bool,
    },
    Interrupted,
    TurnEnded,
    /// A headless run's final answer.
    Result,
    /// Bytes sent into the agent's terminal.
    Typed {
        by: Typist,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Typist {
    Human,
    /// Keys the host pressed at a question before the session (`plan::startup_step`).
    Host,
}

/// Entries oldest first. `earlier`: there are entries before the first one.
#[derive(Debug)]
pub struct Page<'a> {
    pub entries: Vec<(UnixMillis, &'a FactId, &'a Entry)>,
    pub earlier: bool,
}

impl Conversation {
    /// The newest `limit` entries before `before` (all, when `None`), oldest first.
    pub fn page(&self, before: Option<(UnixMillis, &FactId)>, limit: usize) -> Page<'_> {
        let mut newest_first = match before {
            Some((at, fact)) => self.entries.range(..(at, fact.clone())),
            None => self.entries.range(..),
        }
        .rev();
        let mut entries: Vec<_> = newest_first
            .by_ref()
            .take(limit)
            .map(|((at, fact), entry)| (*at, fact, entry))
            .collect();
        let earlier = newest_first.next().is_some();
        entries.reverse();
        Page { entries, earlier }
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn add(&mut self, at: UnixMillis, fact: FactId, entry: Entry) {
        match entry.kind {
            EntryKind::Permission { named: true } => {
                self.asking.insert(entry.run);
            }
            EntryKind::Permission { named: false }
            | EntryKind::ToolCall { .. }
            | EntryKind::Reply
            | EntryKind::Thinking => {}
            EntryKind::ToolResult
            | EntryKind::Interrupted
            | EntryKind::TurnEnded
            | EntryKind::Result
            | EntryKind::Prompt
            | EntryKind::Typed { .. } => {
                self.asking.remove(&entry.run);
            }
        }
        self.entries.insert((at, fact), entry);
    }

    fn authored(&mut self, fact: &Fact<'_>, author: &Author, event: &Event) -> bool {
        match event {
            Event::RunRequested {
                run,
                purpose: RunPurpose::Agent(_) | RunPurpose::Import { .. },
            } => {
                self.agents.insert(*run);
                false
            }
            Event::RunInput { run, .. } if self.agents.contains(run) => {
                let by = match author {
                    Author::Human => Typist::Human,
                    // `Event::may` lets only the human and the host type.
                    _ => Typist::Host,
                };
                let entry = Entry {
                    run: *run,
                    sidechain: false,
                    kind: EntryKind::Typed { by },
                };
                self.add(fact.at, fact.id.clone(), entry);
                true
            }
            _ => false,
        }
    }

    fn observed(&mut self, fact: &Fact<'_>, run: RunId, obs: &Observation) -> bool {
        let Observation::Agent(event) = obs else {
            return false;
        };
        if !self.agents.contains(&run) {
            return false;
        }
        let at = event.at.unwrap_or(fact.at);
        let kind = match &event.what {
            AgentWhat::Prompt { .. } => EntryKind::Prompt,
            AgentWhat::Reply { .. } => EntryKind::Reply,
            AgentWhat::Thinking { .. } => EntryKind::Thinking,
            AgentWhat::ToolCall { call, .. } => {
                let key = (run, call.clone());
                // A result that came first moves under its call.
                let result = self.early.remove(&key).map(|early| {
                    self.entries.remove(&early);
                    early.1
                });
                self.calls.insert(key, (at, fact.id.clone()));
                EntryKind::ToolCall { result }
            }
            AgentWhat::ToolResult { call, .. } => {
                let key = (run, call.clone());
                if let Some(entry) = self.calls.get(&key).and_then(|c| self.entries.get_mut(c))
                    && let EntryKind::ToolCall { result } = &mut entry.kind
                {
                    *result = Some(fact.id.clone());
                    self.asking.remove(&run);
                    return true;
                }
                self.early.insert(key, (at, fact.id.clone()));
                EntryKind::ToolResult
            }
            AgentWhat::PermissionWait { asked } => {
                // `Notification` repeats, without the call, a prompt `PermissionRequest`
                // reported before it (the call's own record may come in between).
                if asked.is_none() && self.asking.contains(&run) {
                    return false;
                }
                EntryKind::Permission {
                    named: asked.is_some(),
                }
            }
            AgentWhat::Interrupted => EntryKind::Interrupted,
            AgentWhat::TurnEnded { .. } => EntryKind::TurnEnded,
            AgentWhat::Result { .. } => EntryKind::Result,
            AgentWhat::Usage { .. } | AgentWhat::Plan(_) | AgentWhat::Other { .. } => {
                return false;
            }
        };
        let entry = Entry {
            run,
            sidechain: event.sidechain,
            kind,
        };
        self.add(at, fact.id.clone(), entry);
        true
    }
}

impl Projection for Conversation {
    const NAME: &'static str = "conversation";
    const VERSION: u32 = 1;
    const READS: &'static [SourceFamily] = &[
        SourceFamily::AgentSession,
        SourceFamily::AgentHeadless,
        SourceFamily::AgentHook,
    ];
    fn apply(&mut self, fact: &Fact<'_>) -> bool {
        match &fact.body {
            FactBody::Authored { author, event } => self.authored(fact, author, event),
            FactBody::Observed { source, obs, .. } => self.observed(fact, source.run, obs),
        }
    }
}
