//! The conversation view: everything an agent said, thought, called, and was told, in the
//! order it happened, with each tool call next to its own result. It keeps fact ids only;
//! the host reads the words from the log, so nothing is shortened here.

use argus_core::event::{Author, Event, RunPurpose};
use argus_core::ids::{FactId, Id128, InputId, RunId, ToolName, UnixMillis};
use argus_core::source::{AgentWhat, AskedCall};
use argus_core::views::conversation::{Conversation, EntryKind, Typist};

mod common;
use common::*;

const T0: i64 = 1_790_000_000_000;

fn kinds(c: &Conversation) -> Vec<(i64, EntryKind)> {
    c.page(None, 100)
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
                    result: Some(result_fact)
                }
            ),
            (5, EntryKind::Reply),
            (6, EntryKind::TurnEnded),
        ]
    );
    let page = c.page(None, 100);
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
                result: Some(result_fact)
            }
        )]
    );
    // The same call id in another run is another call.
    feed.authored(&mut c, T0, Author::Human, agent_requested(2));
    feed.agent(&mut c, &transcript(run(2)), T0 + 5, call("t1", "Bash"));
    assert_eq!(kinds(&c)[1], (5, EntryKind::ToolCall { result: None }));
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
                    result: Some(result_fact)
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
    let page = c.page(None, 2);
    let got: Vec<&FactId> = page.entries.iter().map(|(_, f, _)| *f).collect();
    assert_eq!(got, vec![&facts[3], &facts[4]]);
    assert!(page.earlier);
    let page = c.page(Some((UnixMillis(T0 + 3), &facts[3])), 10);
    let got: Vec<&FactId> = page.entries.iter().map(|(_, f, _)| *f).collect();
    assert_eq!(got, vec![&facts[0], &facts[1], &facts[2]]);
    assert!(!page.earlier);
    assert_eq!(c.len(), 5);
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
    let page = c.page(None, 10);
    assert!(page.entries[0].2.sidechain);
}
