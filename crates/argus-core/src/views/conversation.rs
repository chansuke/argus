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
    /// Calls by run and id, so their result finds them, with what they ask to do
    /// (`call_key`), so a permission prompt finds its call.
    calls: BTreeMap<(RunId, ToolCallId), Call>,
    /// Results that came before their call, shown alone until it comes.
    early: BTreeMap<(RunId, ToolCallId), (UnixMillis, FactId)>,
    /// Runs whose named permission prompt has had no answer yet. It ends with the asked
    /// call's result, a stop, the end of the turn, a new prompt, a result, or keys the
    /// human typed. A `Notification` meanwhile is taken as that prompt again: it names
    /// nothing, so a second prompt reported only by `Notification` cannot be told apart.
    asking: BTreeMap<RunId, Asking>,
    /// Runs whose last attempt ended, and when; a new attempt removes them.
    ended: BTreeMap<RunId, UnixMillis>,
}

#[derive(Debug)]
struct Call {
    entry: (UnixMillis, FactId),
    key: u64,
}

#[derive(Debug)]
struct Asking {
    key: u64,
    /// The asked call, once its record is seen.
    call: Option<ToolCallId>,
}

/// What a call asks to do, as a number: equal name and input give equal keys. FNV-1a,
/// so it is the same on every replay.
fn call_key(name: &ToolName, input: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.0.bytes().chain([0]).chain(input.bytes()) {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    h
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
    ToolCall {
        end: CallEnd,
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

/// How a tool call ended, as far as argus knows.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CallEnd {
    /// No result yet, and its run is still going.
    Open,
    /// `at` is when the result was written; `fact` holds it.
    Result { at: UnixMillis, fact: FactId },
    /// Its run's attempt ended at `at` with no result for it. A result read later (a
    /// transcript is read after the process exits) still replaces this.
    RunEnded { at: UnixMillis },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Typist {
    Human,
    /// Keys the host pressed at a question before the session (`plan::startup_step`).
    Host,
}

/// Entries oldest first. `earlier`: there are entries before the first one. `later`:
/// there are entries after the last one, before the page's end.
#[derive(Debug)]
pub struct Page<'a> {
    pub entries: Vec<(UnixMillis, &'a FactId, &'a Entry)>,
    pub earlier: bool,
    pub later: bool,
}

type Point<'a> = (UnixMillis, &'a FactId);

fn pick<'a>(
    ((at, fact), entry): (&'a (UnixMillis, FactId), &'a Entry),
) -> (UnixMillis, &'a FactId, &'a Entry) {
    (*at, fact, entry)
}

impl Conversation {
    /// Entries before `before` (to the end, when `None`), oldest first. Without `from`:
    /// the newest `limit` of them. With `from`: the oldest `limit` from `from` on, so a
    /// page that starts where another ended leaves nothing out between them.
    pub fn page(
        &self,
        from: Option<Point<'_>>,
        before: Option<Point<'_>>,
        limit: usize,
    ) -> Page<'_> {
        use std::ops::Bound::{Excluded, Included, Unbounded};
        if let (Some(lo), Some(hi)) = (from, before)
            && lo >= hi
        {
            return Page {
                entries: Vec::new(),
                earlier: self.entries.range(..(lo.0, lo.1.clone())).next().is_some(),
                later: false,
            };
        }
        let lo = from.map_or(Unbounded, |(at, f)| Included((at, f.clone())));
        let hi = before.map_or(Unbounded, |(at, f)| Excluded((at, f.clone())));
        let span = self.entries.range((lo, hi));
        let (entries, earlier, later) = match from {
            Some(_) => {
                let mut oldest_first = span;
                let entries: Vec<_> = oldest_first.by_ref().take(limit).map(pick).collect();
                let later = oldest_first.next().is_some();
                (entries, None, later)
            }
            None => {
                let mut newest_first = span.rev();
                let mut entries: Vec<_> = newest_first.by_ref().take(limit).map(pick).collect();
                entries.reverse();
                (entries, Some(newest_first.next().is_some()), false)
            }
        };
        let earlier = earlier.unwrap_or_else(|| match entries.first() {
            Some((at, fact, _)) => self
                .entries
                .range(..(*at, (*fact).clone()))
                .next()
                .is_some(),
            None => {
                from.is_some_and(|(at, f)| self.entries.range(..(at, f.clone())).next().is_some())
            }
        });
        Page {
            entries,
            earlier,
            later,
        }
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn add(&mut self, at: UnixMillis, fact: FactId, entry: Entry) {
        let answers = match entry.kind {
            EntryKind::Permission { .. }
            | EntryKind::ToolCall { .. }
            | EntryKind::ToolResult
            | EntryKind::Reply
            | EntryKind::Thinking
            | EntryKind::Typed { by: Typist::Host } => false,
            EntryKind::Interrupted
            | EntryKind::TurnEnded
            | EntryKind::Result
            | EntryKind::Prompt
            | EntryKind::Typed { by: Typist::Human } => true,
        };
        if answers {
            self.asking.remove(&entry.run);
        }
        self.entries.insert((at, fact), entry);
    }

    /// The run's attempt ended: its open calls will get no result from it.
    fn run_ended(&mut self, run: RunId, at: UnixMillis) -> bool {
        let mut changed = false;
        for (_, call) in self.calls.range((run, ToolCallId(String::new()))..) {
            let Some(entry) = self.entries.get_mut(&call.entry) else {
                continue;
            };
            if entry.run != run {
                break;
            }
            if let EntryKind::ToolCall { end } = &mut entry.kind
                && *end == CallEnd::Open
            {
                *end = CallEnd::RunEnded { at };
                changed = true;
            }
        }
        changed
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
            Event::RunStarted { run, .. } if self.agents.contains(run) => {
                self.ended.remove(run);
                false
            }
            Event::RunFinished { run, .. } if self.agents.contains(run) => {
                self.ended.insert(*run, fact.at);
                self.run_ended(*run, fact.at)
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
            AgentWhat::ToolCall {
                call,
                name,
                input_json,
                ..
            } => {
                let key = (run, call.clone());
                // A result that came first moves under its call.
                let end = match self.early.remove(&key) {
                    Some((at, fact)) => {
                        self.entries.remove(&(at, fact.clone()));
                        CallEnd::Result { at, fact }
                    }
                    None => CallEnd::Open,
                };
                let what = call_key(name, input_json);
                if let Some(asking) = self.asking.get_mut(&run)
                    && asking.key == what
                    && asking.call.is_none()
                {
                    // A result that came first answered it already.
                    match end {
                        CallEnd::Result { .. } => {
                            self.asking.remove(&run);
                        }
                        CallEnd::Open | CallEnd::RunEnded { .. } => {
                            asking.call = Some(call.clone())
                        }
                    }
                }
                // Read after its run ended: no result will come from that attempt.
                let end = match (end, self.ended.get(&run)) {
                    (CallEnd::Open, Some(at)) => CallEnd::RunEnded { at: *at },
                    (end, _) => end,
                };
                let entry = (at, fact.id.clone());
                self.calls.insert(key, Call { entry, key: what });
                EntryKind::ToolCall { end }
            }
            AgentWhat::ToolResult { call, .. } => {
                let key = (run, call.clone());
                if self
                    .asking
                    .get(&run)
                    .is_some_and(|a| a.call.as_ref() == Some(call))
                {
                    self.asking.remove(&run);
                }
                if let Some(entry) = self
                    .calls
                    .get(&key)
                    .and_then(|c| self.entries.get_mut(&c.entry))
                    && let EntryKind::ToolCall { end } = &mut entry.kind
                {
                    *end = CallEnd::Result {
                        at,
                        fact: fact.id.clone(),
                    };
                    return true;
                }
                self.early.insert(key, (at, fact.id.clone()));
                EntryKind::ToolResult
            }
            AgentWhat::PermissionWait { asked } => {
                match asked {
                    // `Notification` repeats, without the call, a prompt
                    // `PermissionRequest` reported before it.
                    None if self.asking.contains_key(&run) => return false,
                    None => {}
                    Some(asked) => {
                        let key = call_key(&asked.name, &asked.input_json);
                        self.asking.insert(run, Asking { key, call: None });
                    }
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
