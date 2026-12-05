//! The conversation view: everything an agent said, thought, called, and was told, in the
//! order it happened, with each tool call next to its own result. It keeps fact ids only;
//! the host reads the words from the log, so nothing is shortened here.

use argus_core::event::{Author, Event, RunPurpose};
use argus_core::ids::{FactId, Id128, InputId, RunId, ToolName, UnixMillis};
use argus_core::source::{AgentWhat, AskedCall};
use argus_core::views::conversation::{CallEnd, Conversation, EntryKind, Typist};

mod common;
use common::*;

const T0: i64 = 1_790_000_000_000;

fn kinds(c: &Conversation) -> Vec<(i64, EntryKind)> {
    c.page(None, None, 100)
        .entries
        .into_iter()
        .map(|(at, _, e)| (at.0 - T0, e.kind.clone()))
        .collect()
}

fn input(run: RunId, n: u8, by: Author, bytes: &[u8]) -> (Author, Event) {
    let event = Event::RunInput {
        input: InputId(Id128(u128::from(n))),
        run,
        bytes: bytes.to_vec(),
    };
    (by, event)
}

#[test]
fn the_conversation_lists_what_the_agent_did_with_each_call_beside_its_result() {
    let mut c = Conversation::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut c, T0, Author::Human, agent_requested(1));
    feed.agent(
        &mut c,
        &src,
        T0 + 1,
        AgentWhat::Prompt {
            text: "fix it".into(),
        },
    );
    feed.agent(
        &mut c,
        &src,
        T0 + 2,
        AgentWhat::Thinking {
            text: "look first".into(),
        },
    );
    let (call_fact, changed) = feed.agent(&mut c, &src, T0 + 3, call("t1", "Bash"));
    assert!(changed);
    let (result_fact, changed) = feed.agent(&mut c, &src, T0 + 4, result("t1", false));
    assert!(changed, "a result changes what its call shows");
    feed.agent(&mut c, &src, T0 + 5, reply("done"));
    feed.agent(
        &mut c,
        &src,
        T0 + 6,
        AgentWhat::TurnEnded { stop_reason: None },
    );
    // Bookkeeping is not conversation.
    let usage = AgentWhat::Usage {
        message: None,
        usage: Default::default(),
    };
    let (_, changed) = feed.agent(&mut c, &src, T0 + 7, usage);
    assert!(!changed);

    assert_eq!(
        kinds(&c),
        vec![
            (1, EntryKind::Prompt),
            (2, EntryKind::Thinking),
            (
                3,
                EntryKind::ToolCall {
                    end: CallEnd::Result {
                        at: UnixMillis(T0 + 4),
                        fact: result_fact
                    }
                }
            ),
            (5, EntryKind::Reply),
            (6, EntryKind::TurnEnded),
        ]
    );
    let page = c.page(None, None, 100);
    let (_, fact, entry) = &page.entries[2];
    assert_eq!((*fact, entry.run), (&call_fact, run(1)));
}

#[test]
fn only_coding_agents_and_imports_are_conversations() {
    let mut c = Conversation::default();
    let mut feed = Feed::default();
    feed.authored(&mut c, T0, Author::Human, agent_requested(1));
    feed.authored(
        &mut c,
        T0,
        Author::Human,
        Event::RunRequested {
            run: run(2),
            purpose: RunPurpose::Summarize {
                window: argus_core::period::Window {
                    width: argus_core::period::BucketWidth::M15,
                    start: UnixMillis(T0),
                },
                llm: llm(),
            },
        },
    );
    feed.agent(&mut c, &transcript(run(1)), T0 + 1, reply("mine"));
    let (_, changed) = feed.agent(&mut c, &headless(run(2)), T0 + 2, reply("a summary"));
    assert!(
        !changed,
        "a summary run's words are not the job's conversation"
    );
    // A record of a run argus never requested (a log of an unknown run).
    let (_, changed) = feed.agent(&mut c, &transcript(run(9)), T0 + 3, reply("?"));
    assert!(!changed);
    assert_eq!(kinds(&c), vec![(1, EntryKind::Reply)]);
}

#[test]
fn a_result_that_comes_before_its_call_is_shown_with_the_call_once_it_comes() {
    let mut c = Conversation::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut c, T0, Author::Human, agent_requested(1));
    let (result_fact, _) = feed.agent(&mut c, &src, T0 + 4, result("t1", true));
    assert_eq!(
        kinds(&c),
        vec![(4, EntryKind::ToolResult)],
        "shown alone meanwhile"
    );
    feed.agent(&mut c, &src, T0 + 3, call("t1", "Bash"));
    assert_eq!(
        kinds(&c),
        vec![(
            3,
            EntryKind::ToolCall {
                end: CallEnd::Result {
                    at: UnixMillis(T0 + 4),
                    fact: result_fact
                }
            }
        )]
    );
    // The same call id in another run is another call.
    feed.authored(&mut c, T0, Author::Human, agent_requested(2));
    feed.agent(&mut c, &transcript(run(2)), T0 + 5, call("t1", "Bash"));
    assert_eq!(
        kinds(&c)[1],
        (5, EntryKind::ToolCall { end: CallEnd::Open })
    );
}

#[test]
fn what_the_human_typed_and_the_keys_the_host_pressed_are_shown_with_who_did_it() {
    let mut c = Conversation::default();
    let mut feed = Feed::default();
    feed.authored(&mut c, T0, Author::Human, agent_requested(1));
    let (by, event) = input(run(1), 1, Author::Host, b"\x1b[B");
    feed.authored(&mut c, T0 + 1, by, event);
    let (by, event) = input(run(1), 2, Author::Human, b"try again\r");
    feed.authored(&mut c, T0 + 2, by, event);
    // Keys for a run that is not a conversation.
    let (by, event) = input(run(7), 3, Author::Human, b"x");
    let (_, changed) = feed.authored(&mut c, T0 + 3, by, event);
    assert!(!changed);
    assert_eq!(
        kinds(&c),
        vec![
            (1, EntryKind::Typed { by: Typist::Host }),
            (2, EntryKind::Typed { by: Typist::Human }),
        ]
    );
}

#[test]
fn a_permission_prompt_is_one_entry_though_two_hooks_report_it() {
    let mut c = Conversation::default();
    let mut feed = Feed::default();
    let h = hook(run(1));
    feed.authored(&mut c, T0, Author::Human, agent_requested(1));
    let asked = AskedCall {
        name: ToolName("Bash".into()),
        input_json: r#"{"command":"ls"}"#.into(),
    };
    feed.agent(
        &mut c,
        &h,
        T0 + 1,
        AgentWhat::PermissionWait { asked: Some(asked) },
    );
    // `Notification` comes later and names nothing.
    let (_, changed) = feed.agent(
        &mut c,
        &h,
        T0 + 7,
        AgentWhat::PermissionWait { asked: None },
    );
    assert!(!changed);
    feed.agent(&mut c, &h, T0 + 8, AgentWhat::Interrupted);
    // A prompt only `Notification` reported (a sandboxed command's network request).
    feed.agent(
        &mut c,
        &h,
        T0 + 9,
        AgentWhat::PermissionWait { asked: None },
    );
    assert_eq!(
        kinds(&c),
        vec![
            (1, EntryKind::Permission { named: true }),
            (8, EntryKind::Interrupted),
            (9, EntryKind::Permission { named: false }),
        ]
    );
}

/// The order Claude Code 2.1.329 used (2026-11-30): the hook as the menu appears, then the
/// call's own transcript record, then `Notification` about six seconds later.
#[test]
fn a_permission_prompt_is_one_entry_though_its_call_comes_between_the_two_hooks() {
    let mut c = Conversation::default();
    let mut feed = Feed::default();
    let h = hook(run(1));
    let src = transcript(run(1));
    feed.authored(&mut c, T0, Author::Human, agent_requested(1));
    let asked = AskedCall {
        name: ToolName("Bash".into()),
        input_json: "{}".into(),
    };
    feed.agent(
        &mut c,
        &h,
        T0 + 1,
        AgentWhat::PermissionWait { asked: Some(asked) },
    );
    feed.agent(&mut c, &src, T0 + 2, call("t1", "Bash"));
    let (_, changed) = feed.agent(
        &mut c,
        &h,
        T0 + 7,
        AgentWhat::PermissionWait { asked: None },
    );
    assert!(!changed, "the same prompt, still on screen");
    // Answered: the call ran. A later prompt that names nothing is a prompt of its own.
    let (result_fact, _) = feed.agent(&mut c, &src, T0 + 8, result("t1", false));
    feed.agent(
        &mut c,
        &h,
        T0 + 9,
        AgentWhat::PermissionWait { asked: None },
    );
    assert_eq!(
        kinds(&c),
        vec![
            (1, EntryKind::Permission { named: true }),
            (
                2,
                EntryKind::ToolCall {
                    end: CallEnd::Result {
                        at: UnixMillis(T0 + 8),
                        fact: result_fact
                    }
                }
            ),
            (9, EntryKind::Permission { named: false }),
        ]
    );
}

#[test]
fn a_page_is_the_newest_entries_before_a_point_oldest_first() {
    let mut c = Conversation::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut c, T0, Author::Human, agent_requested(1));
    let facts: Vec<FactId> = (0..5)
        .map(|i| feed.agent(&mut c, &src, T0 + i, reply("r")).0)
        .collect();
    let at = |i: usize| (UnixMillis(T0 + i as i64), &facts[i]);
    let got = |page: &argus_core::views::conversation::Page<'_>| -> Vec<FactId> {
        page.entries.iter().map(|(_, f, _)| (*f).clone()).collect()
    };
    let page = c.page(None, None, 2);
    assert_eq!(got(&page), facts[3..5]);
    assert!(page.earlier && !page.later);
    let page = c.page(None, Some(at(3)), 10);
    assert_eq!(got(&page), facts[0..3]);
    assert!(!page.earlier && !page.later);
    assert_eq!(c.len(), 5);

    // From a point on: the oldest entries there, so nothing between two pages is skipped.
    let page = c.page(Some(at(1)), None, 2);
    assert_eq!(got(&page), facts[1..3]);
    assert!(page.earlier && page.later);
    let page = c.page(Some(at(1)), Some(at(4)), 10);
    assert_eq!(got(&page), facts[1..4]);
    assert!(
        page.earlier && !page.later,
        "what is past `before` is not `later`"
    );
}

#[test]
fn subagent_records_are_marked_as_such() {
    let mut c = Conversation::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut c, T0, Author::Human, agent_requested(1));
    feed.record(
        &mut c,
        &src,
        T0 + 1,
        "a1",
        None,
        true,
        reply("from a subagent"),
    );
    let page = c.page(None, None, 10);
    assert!(page.entries[0].2.sidechain);
}

/// A call that never got a result is not "running" once its run has ended.
#[test]
fn a_call_left_open_when_its_run_ends_says_so_until_a_result_comes() {
    let mut c = Conversation::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut c, T0, Author::Human, agent_requested(1));
    feed.agent(&mut c, &src, T0 + 1, call("t1", "Bash"));
    feed.agent(&mut c, &src, T0 + 2, call("t2", "Bash"));
    feed.agent(&mut c, &src, T0 + 3, result("t2", false));
    let (_, changed) = feed.authored(&mut c, T0 + 9, Author::Host, finished(1, 0));
    assert!(changed);
    let ends: Vec<CallEnd> = kinds(&c)
        .into_iter()
        .map(|(_, k)| match k {
            EntryKind::ToolCall { end } => end,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        ends[0],
        CallEnd::RunEnded {
            at: UnixMillis(T0 + 9)
        }
    );
    assert!(
        matches!(ends[1], CallEnd::Result { .. }),
        "an answered call stays answered"
    );
    // The transcript is read after the process exits, so a result can still come.
    let (late, _) = feed.agent(&mut c, &src, T0 + 5, result("t1", true));
    assert_eq!(
        kinds(&c)[0].1,
        EntryKind::ToolCall {
            end: CallEnd::Result {
                at: UnixMillis(T0 + 5),
                fact: late
            }
        }
    );
}

/// Only an answer to the asked call ends a named prompt: another call's result, run in
/// parallel, does not, so its `Notification` is still the same prompt.
#[test]
fn another_calls_result_does_not_end_a_permission_prompt() {
    let mut c = Conversation::default();
    let mut feed = Feed::default();
    let h = hook(run(1));
    let src = transcript(run(1));
    feed.authored(&mut c, T0, Author::Human, agent_requested(1));
    feed.agent(&mut c, &src, T0 + 1, call("read", "Read"));
    let asked = AskedCall {
        name: ToolName("Bash".into()),
        input_json: "{}".into(),
    };
    feed.agent(
        &mut c,
        &h,
        T0 + 2,
        AgentWhat::PermissionWait { asked: Some(asked) },
    );
    feed.agent(&mut c, &src, T0 + 3, call("bash", "Bash"));
    feed.agent(&mut c, &src, T0 + 4, result("read", false));
    let (_, changed) = feed.agent(
        &mut c,
        &h,
        T0 + 8,
        AgentWhat::PermissionWait { asked: None },
    );
    assert!(!changed, "still the Bash prompt");
    feed.agent(&mut c, &src, T0 + 9, result("bash", false));
    let (_, changed) = feed.agent(
        &mut c,
        &h,
        T0 + 10,
        AgentWhat::PermissionWait { asked: None },
    );
    assert!(changed, "the Bash prompt was answered; this one is new");
}

/// Claude reports a prompt before writing its call (seen 2026-11-30), so a prompt is tied
/// only to a call that comes after it. A call already there may be another one with the
/// same input, so its result does not end the prompt; a stop or the end of the turn does.
#[test]
fn a_prompt_is_tied_only_to_a_call_that_comes_after_it() {
    let mut c = Conversation::default();
    let mut feed = Feed::default();
    let h = hook(run(1));
    let src = transcript(run(1));
    feed.authored(&mut c, T0, Author::Human, agent_requested(1));
    feed.agent(&mut c, &src, T0 + 1, call("t1", "Bash"));
    let asked = AskedCall {
        name: ToolName("Bash".into()),
        input_json: "{}".into(),
    };
    feed.agent(
        &mut c,
        &h,
        T0 + 2,
        AgentWhat::PermissionWait { asked: Some(asked) },
    );
    feed.agent(&mut c, &src, T0 + 3, result("t1", false));
    let (_, changed) = feed.agent(
        &mut c,
        &h,
        T0 + 9,
        AgentWhat::PermissionWait { asked: None },
    );
    assert!(!changed);
    feed.agent(
        &mut c,
        &src,
        T0 + 10,
        AgentWhat::TurnEnded { stop_reason: None },
    );
    let (_, changed) = feed.agent(
        &mut c,
        &h,
        T0 + 11,
        AgentWhat::PermissionWait { asked: None },
    );
    assert!(changed);
}

/// The transcript is read after the process exits: a call read then has no result to wait
/// for, unless the run starts again.
#[test]
fn a_call_read_after_its_run_ended_is_not_running() {
    let mut c = Conversation::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut c, T0, Author::Human, agent_requested(1));
    feed.authored(&mut c, T0, Author::Host, started(1));
    feed.authored(&mut c, T0 + 9, Author::Host, finished(1, 0));
    feed.agent(&mut c, &src, T0 + 5, call("late", "Bash"));
    assert_eq!(
        kinds(&c)[0].1,
        EntryKind::ToolCall {
            end: CallEnd::RunEnded {
                at: UnixMillis(T0 + 9)
            }
        }
    );
    feed.authored(&mut c, T0 + 20, Author::Host, started(1));
    feed.agent(&mut c, &src, T0 + 21, call("again", "Bash"));
    assert_eq!(kinds(&c)[1].1, EntryKind::ToolCall { end: CallEnd::Open });
}

/// A result that comes before its call still answers the prompt that asked for the call.
#[test]
fn a_prompt_ends_when_its_call_comes_with_a_result_already_in() {
    let mut c = Conversation::default();
    let mut feed = Feed::default();
    let h = hook(run(1));
    let src = transcript(run(1));
    feed.authored(&mut c, T0, Author::Human, agent_requested(1));
    let asked = AskedCall {
        name: ToolName("Bash".into()),
        input_json: "{}".into(),
    };
    feed.agent(
        &mut c,
        &h,
        T0 + 1,
        AgentWhat::PermissionWait { asked: Some(asked) },
    );
    feed.agent(&mut c, &src, T0 + 3, result("t1", false));
    feed.agent(&mut c, &src, T0 + 2, call("t1", "Bash"));
    let (_, changed) = feed.agent(
        &mut c,
        &h,
        T0 + 9,
        AgentWhat::PermissionWait { asked: None },
    );
    assert!(changed, "the asked call was answered; this prompt is new");
}

/// Two open calls that ask the same: a prompt reported after both cannot say which one it
/// is about, so it is tied to neither.
#[test]
fn a_prompt_is_not_tied_to_one_of_two_equal_open_calls() {
    let mut c = Conversation::default();
    let mut feed = Feed::default();
    let h = hook(run(1));
    let src = transcript(run(1));
    feed.authored(&mut c, T0, Author::Human, agent_requested(1));
    feed.agent(&mut c, &src, T0 + 1, call("a", "Bash"));
    feed.agent(&mut c, &src, T0 + 2, call("b", "Bash"));
    let asked = AskedCall {
        name: ToolName("Bash".into()),
        input_json: "{}".into(),
    };
    feed.agent(
        &mut c,
        &h,
        T0 + 3,
        AgentWhat::PermissionWait { asked: Some(asked) },
    );
    feed.agent(&mut c, &src, T0 + 4, result("a", false));
    let (_, changed) = feed.agent(
        &mut c,
        &h,
        T0 + 9,
        AgentWhat::PermissionWait { asked: None },
    );
    assert!(
        !changed,
        "maybe b's prompt still; a guess could make it a second entry"
    );
}
