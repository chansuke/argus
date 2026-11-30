//! Runs, timeline, progress, transcript and stats, fed facts directly: what the Glance and timeline screens show
//! for a given sequence of authored events and observed agent records.

use std::path::PathBuf;

use argus_core::event::{Author, Event, RunOutcome, RunPurpose, TaskPatch, TaskState};
use argus_core::ids::{Attempt, Id128, RunId, TaskKey, ToolName, UnixMillis};
use argus_core::models::AgentCli;
use argus_core::period::{BucketWidth, Window};
use argus_core::source::{AgentWhat, AskedCall, Observation, PlanOp, PlanStatus, TokenUsage};
use argus_core::views::progress::{Activity, PlanNode, Progress, WaitReason};
use argus_core::views::runs::{Due, MAX_ATTEMPTS, Runs};
use argus_core::views::timeline::{ItemKind, Lane, Timeline};

mod common;
use common::*;

// ---------------------------------------------------------------- timeline

#[test]
fn a_tool_result_closes_its_call_instead_of_adding_an_item() {
    let mut tl = Timeline::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut tl, T0, Author::Human, agent_requested(1));
    let (call_fact, changed) = feed.agent(&mut tl, &src, T0 + 10, call("t1", "Bash"));
    assert!(changed);
    let (_, changed) = feed.agent(&mut tl, &src, T0 + 50, result("t1", true));
    assert!(changed);

    let calls: Vec<_> = tl
        .range(UnixMillis(T0), UnixMillis(T0 + M15))
        .filter(|(_, _, item)| matches!(item.kind, ItemKind::ToolCall { .. }))
        .collect();
    assert_eq!(calls.len(), 1, "{calls:#?}");
    let (at, id, item) = &calls[0];
    assert_eq!((*at, *id), (UnixMillis(T0 + 10), &call_fact));
    assert_eq!(item.lane, Lane::Agent(run(1)));
    assert_eq!(item.ended_at, Some(UnixMillis(T0 + 50)));
    assert!(matches!(
        &item.kind,
        ItemKind::ToolCall { name, ok: Some(false) } if name.0 == "Bash"
    ));
}

#[test]
fn items_are_ordered_by_domain_time_not_arrival() {
    let mut tl = Timeline::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut tl, T0, Author::Human, agent_requested(1));
    let (late, _) = feed.agent(&mut tl, &src, T0 + 300, reply("second"));
    // An imported older record arrives after a newer one.
    let (early, _) = feed.agent(&mut tl, &src, T0 + 100, reply("first"));
    let replies: Vec<_> = tl
        .range(UnixMillis(T0), UnixMillis(T0 + M15))
        .filter(|(_, _, i)| matches!(i.kind, ItemKind::Reply))
        .map(|(at, id, i)| (at, id.clone(), i.title.clone()))
        .collect();
    assert_eq!(
        replies,
        vec![
            (UnixMillis(T0 + 100), early, "first".to_owned()),
            (UnixMillis(T0 + 300), late, "second".to_owned()),
        ]
    );
    // `range` is half-open.
    assert_eq!(
        tl.range(UnixMillis(T0 + 100), UnixMillis(T0 + 300))
            .filter(|(_, _, i)| matches!(i.kind, ItemKind::Reply))
            .count(),
        1
    );
}

#[test]
fn each_fact_lands_in_the_lane_of_who_acted() {
    let mut tl = Timeline::default();
    let mut feed = Feed::default();
    let window = Window {
        width: BucketWidth::M15,
        start: UnixMillis(T0),
    };
    feed.authored(&mut tl, T0, Author::Human, agent_requested(1));
    feed.authored(
        &mut tl,
        T0 + 1,
        Author::Policy,
        Event::RunRequested {
            run: run(2),
            purpose: RunPurpose::Summarize { window, llm: llm() },
        },
    );
    feed.authored(&mut tl, T0 + 2, Author::Host, started(1));
    feed.authored(&mut tl, T0 + 3, Author::Host, started(2));
    feed.agent(&mut tl, &transcript(run(1)), T0 + 4, reply("on it"));
    feed.agent(&mut tl, &headless(run(2)), T0 + 5, reply("summary"));
    feed.authored(&mut tl, T0 + 6, Author::Human, set(1, None, 1, DONE));
    feed.authored(&mut tl, T0 + 7, Author::Host, finished(1, 0));

    let lanes: Vec<_> = tl
        .range(UnixMillis(T0), UnixMillis(T0 + M15))
        .map(|(_, _, i)| i.lane.clone())
        .collect();
    assert_eq!(
        lanes,
        vec![
            Lane::Agent(run(1)),
            Lane::Run(run(2)),
            Lane::Agent(run(1)),
            Lane::Run(run(2)),
            Lane::Agent(run(1)),
            Lane::Run(run(2)),
            Lane::Human,
            Lane::Agent(run(1)),
        ]
    );
    // The run's start item is closed when the attempt finishes.
    let start = tl
        .range(UnixMillis(T0 + 2), UnixMillis(T0 + 3))
        .next()
        .unwrap();
    assert!(matches!(start.2.kind, ItemKind::RunLifecycle));
    assert_eq!(start.2.ended_at, Some(UnixMillis(T0 + 7)));
}

#[test]
fn bookkeeping_changes_nothing_visible() {
    let mut tl = Timeline::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut tl, T0, Author::Human, agent_requested(1));
    let before = tl.range(UnixMillis(0), UnixMillis(i64::MAX)).count();
    let usage = AgentWhat::Usage {
        message: Some("msg_1".into()),
        usage: TokenUsage::default(),
    };
    assert!(!feed.agent(&mut tl, &src, T0 + 1, usage).1);
    let other = AgentWhat::Other {
        tag: "ai-title".into(),
    };
    assert!(!feed.agent(&mut tl, &src, T0 + 2, other).1);
    assert_eq!(
        tl.range(UnixMillis(0), UnixMillis(i64::MAX)).count(),
        before
    );

    // An unreadable record is never hidden.
    let unknown = Observation::Unrecognized {
        reason: "new record type".into(),
    };
    assert!(feed.observed(&mut tl, &src, T0 + 3, unknown).1);
    assert!(
        tl.range(UnixMillis(0), UnixMillis(i64::MAX))
            .any(|(_, _, i)| matches!(i.kind, ItemKind::Unrecognized))
    );
}

#[test]
fn coarse_buckets_are_folds_of_fine_ones() {
    let mut tl = Timeline::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut tl, T0, Author::Human, agent_requested(1));
    // Calls spread over the first hour: 1 in the first quarter, 2 in the second (one
    // failing), none in the third, 1 in the fourth; then 1 in the next hour.
    let calls = [
        (T0 + 1_000, true),
        (T0 + M15 + 1_000, true),
        (T0 + M15 + 2_000, false),
        (T0 + 3 * M15 + 5, true),
        (T0 + 4 * M15 + 7, true),
    ];
    for (i, (at, ok)) in calls.iter().enumerate() {
        let id = format!("t{i}");
        feed.agent(&mut tl, &src, *at, call(&id, "Read"));
        feed.agent(&mut tl, &src, *at + 1, result(&id, !ok));
    }
    feed.authored(
        &mut tl,
        T0 + M15 + 3_000,
        Author::Human,
        set(1, None, 1, DONE),
    );

    let lane = Lane::Agent(run(1));
    let fine = tl.buckets(BucketWidth::M15, UnixMillis(T0), UnixMillis(T0 + 8 * M15));
    let starts: Vec<_> = fine.iter().map(|b| b.window.start.0 - T0).collect();
    // Only windows with activity; the empty third quarter is absent.
    assert_eq!(starts, vec![0, M15, 3 * M15, 4 * M15]);
    let counts: Vec<_> = fine
        .iter()
        .map(|b| {
            let c = b.counts[&lane];
            (c.tool_calls, c.tool_errors)
        })
        .collect();
    assert_eq!(counts, vec![(1, 0), (2, 1), (1, 0), (1, 0)]);

    let hours = tl.buckets(BucketWidth::H1, UnixMillis(T0), UnixMillis(T0 + 8 * M15));
    assert_eq!(hours.len(), 2);
    assert_eq!(hours[0].window.start, UnixMillis(T0));
    assert_eq!(hours[0].window.width, BucketWidth::H1);
    assert_eq!(hours[0].counts[&lane].tool_calls, 4);
    assert_eq!(hours[0].counts[&lane].tool_errors, 1);
    assert_eq!(hours[1].counts[&lane].tool_calls, 1);
    assert!(hours[0].counts.contains_key(&Lane::Human));

    // `from` inside a window still yields the whole window it falls in.
    let mid = tl.buckets(BucketWidth::H1, UnixMillis(T0 + 5), UnixMillis(T0 + M15));
    assert_eq!(mid.len(), 1);
    assert_eq!(mid[0].counts[&lane].tool_calls, 4);
}

#[test]
fn ended_active_windows_wait_for_a_summary_until_one_is_requested() {
    let mut tl = Timeline::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut tl, T0, Author::Human, agent_requested(1));
    feed.agent(&mut tl, &src, T0 + 10, reply("a"));
    feed.agent(&mut tl, &src, T0 + 2 * M15 + 10, reply("b"));
    feed.agent(&mut tl, &src, T0 + 3 * M15 + 10, reply("c"));

    let w = |q: i64| Window {
        width: BucketWidth::M15,
        start: UnixMillis(T0 + q * M15),
    };
    // The window holding `now` has not ended; the empty second window had no activity.
    let now = UnixMillis(T0 + 3 * M15 + 20);
    assert_eq!(tl.unsummarized(BucketWidth::M15, now), vec![w(0), w(2)]);

    feed.authored(
        &mut tl,
        now.0,
        Author::Policy,
        Event::RunRequested {
            run: run(9),
            purpose: RunPurpose::Summarize {
                window: w(0),
                llm: llm(),
            },
        },
    );
    assert_eq!(tl.unsummarized(BucketWidth::M15, now), vec![w(2)]);

    let summary = AgentWhat::Result {
        text: "fixed the gate".into(),
        is_error: false,
    };
    let (summary_fact, _) = feed.agent(&mut tl, &headless(run(9)), now.0 + 1, summary);
    feed.authored(&mut tl, now.0 + 2, Author::Host, finished(9, 0));
    let first = &tl.buckets(BucketWidth::M15, UnixMillis(T0), UnixMillis(T0 + M15))[0];
    assert_eq!(first.summary, Some(summary_fact));

    let hour = Window {
        width: BucketWidth::H1,
        start: UnixMillis(T0),
    };
    assert_eq!(
        tl.unsummarized(BucketWidth::H1, UnixMillis(T0 + 5 * M15)),
        vec![hour]
    );
}

// ---------------------------------------------------------------- progress

fn observed_share(p: &Progress) -> Vec<(RunId, f64, bool)> {
    p.tree()
        .roots
        .iter()
        .filter_map(|n| match n {
            PlanNode::Observed {
                run,
                share,
                counted,
                ..
            } => Some((**run, share.get(), *counted)),
            PlanNode::Task { .. } => None,
        })
        .collect()
}

#[test]
fn the_agents_own_plan_tool_gives_progress_without_cooperation() {
    let mut p = Progress::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut p, T0, Author::Human, agent_requested(1));
    let plan = todo(&[
        ("Ground", PlanStatus::Completed),
        ("Sketch", PlanStatus::InProgress),
        ("Gone", PlanStatus::Deleted),
    ]);
    assert!(feed.agent(&mut p, &src, T0 + 1, plan).1);
    // Deleted items leave the denominator.
    assert_eq!(p.share().unwrap().get(), 0.5);
    assert_eq!(observed_share(&p), vec![(run(1), 0.5, true)]);

    let upsert = AgentWhat::Plan(PlanOp::Upsert {
        task: "7".into(),
        subject: Some("Ship".into()),
        status: Some(PlanStatus::Completed),
    });
    feed.agent(&mut p, &src, T0 + 2, upsert);
    let tree = p.tree();
    let PlanNode::Observed { plan, .. } = &tree.roots[0] else {
        panic!("{tree:#?}")
    };
    let subjects: Vec<_> = plan.items.values().map(|(s, _)| s.as_str()).collect();
    assert_eq!(subjects, vec!["Ground", "Sketch", "Gone", "Ship"]);
    assert!((p.share().unwrap().get() - 2.0 / 3.0).abs() < 1e-9);
}

#[test]
fn no_plan_is_not_the_same_as_nothing_done() {
    let mut p = Progress::default();
    let mut feed = Feed::default();
    feed.authored(&mut p, T0, Author::Human, agent_requested(1));
    feed.agent(&mut p, &transcript(run(1)), T0 + 1, call("t1", "Bash"));
    assert_eq!(p.share(), None);
    // A plan whose every item was deleted, or every task dropped, measures nothing either.
    feed.agent(
        &mut p,
        &transcript(run(1)),
        T0 + 2,
        todo(&[("gone", PlanStatus::Deleted)]),
    );
    feed.authored(
        &mut p,
        T0 + 3,
        Author::Human,
        set(1, None, 1, TaskState::Dropped),
    );
    assert_eq!(p.share(), None);
    feed.authored(
        &mut p,
        T0 + 4,
        Author::Human,
        set(2, None, 1, TaskState::Pending),
    );
    assert_eq!(p.share().map(|s| s.get()), Some(0.0));
}

#[test]
fn self_reported_tasks_replace_the_observed_plan_of_that_run() {
    let mut p = Progress::default();
    let mut feed = Feed::default();
    feed.authored(&mut p, T0, Author::Human, agent_requested(1));
    feed.agent(
        &mut p,
        &transcript(run(1)),
        T0 + 1,
        todo(&[("a", PlanStatus::Completed), ("b", PlanStatus::Completed)]),
    );
    feed.authored(&mut p, T0 + 2, Author::Agent(run(1)), set(1, None, 1, DONE));
    feed.authored(
        &mut p,
        T0 + 3,
        Author::Agent(run(1)),
        set(2, None, 1, TaskState::InProgress),
    );
    // Counted once, from the self-report; the observed plan is still listed.
    assert_eq!(p.share().unwrap().get(), 0.5);
    assert_eq!(observed_share(&p), vec![(run(1), 1.0, false)]);
}

#[test]
fn a_human_plan_is_the_skeleton_and_subtasks_split_their_parents_share() {
    let mut p = Progress::default();
    let mut feed = Feed::default();
    feed.authored(&mut p, T0, Author::Human, agent_requested(1));
    feed.authored(&mut p, T0 + 1, Author::Human, set(1, None, 3, DONE));
    feed.authored(
        &mut p,
        T0 + 2,
        Author::Human,
        set(2, None, 1, TaskState::Pending),
    );
    feed.authored(
        &mut p,
        T0 + 3,
        Author::Human,
        set(3, None, 5, TaskState::Dropped),
    );
    assert_eq!(p.share().unwrap().get(), 0.75);

    // The agent attaches work under the human's second task: done + pending halves it.
    feed.authored(
        &mut p,
        T0 + 4,
        Author::Agent(run(1)),
        set(21, Some(2), 1, DONE),
    );
    feed.authored(
        &mut p,
        T0 + 5,
        Author::Agent(run(1)),
        set(
            22,
            Some(2),
            1,
            TaskState::Blocked {
                reason: "needs a key".into(),
            },
        ),
    );
    // The agent's observed plan is listed but the human plan decides.
    feed.agent(
        &mut p,
        &transcript(run(1)),
        T0 + 6,
        todo(&[("x", PlanStatus::Completed)]),
    );
    assert_eq!(p.share().unwrap().get(), 0.875);
    assert_eq!(observed_share(&p), vec![(run(1), 1.0, false)]);

    let tree = p.tree();
    let shares: Vec<_> = tree
        .roots
        .iter()
        .filter_map(|n| match n {
            PlanNode::Task {
                key,
                share,
                children,
                ..
            } => Some((**key, share.get(), children.len())),
            PlanNode::Observed { .. } => None,
        })
        .collect();
    assert_eq!(
        shares,
        vec![(task(1), 1.0, 0), (task(2), 0.5, 2), (task(3), 0.0, 0)]
    );
}

#[test]
fn task_patches_assign_only_the_fields_they_carry() {
    let mut p = Progress::default();
    let mut feed = Feed::default();
    feed.authored(
        &mut p,
        T0,
        Author::Human,
        set(1, None, 1, TaskState::Pending),
    );
    feed.authored(
        &mut p,
        T0 + 1,
        Author::Human,
        set(2, Some(1), 1, TaskState::Pending),
    );
    let done = Event::TaskSet {
        task: task(2),
        patch: TaskPatch {
            state: Some(DONE),
            ..TaskPatch::default()
        },
    };
    feed.authored(&mut p, T0 + 2, Author::Human, done);
    assert_eq!(p.share().unwrap().get(), 1.0);

    // `Some(None)` moves the task to the top level; its title is kept.
    let detach = Event::TaskSet {
        task: task(2),
        patch: TaskPatch {
            parent: Some(None),
            ..TaskPatch::default()
        },
    };
    feed.authored(&mut p, T0 + 3, Author::Human, detach);
    assert_eq!(p.share().unwrap().get(), 0.5);
    let tree = p.tree();
    let PlanNode::Task { node, .. } = &tree.roots[1] else {
        panic!("{tree:#?}")
    };
    assert_eq!(node.title, "task 2");
    assert_eq!(node.updated_at, UnixMillis(T0 + 3));
}

#[test]
fn a_parent_cycle_neither_hangs_nor_counts_a_task_twice() {
    let mut p = Progress::default();
    let mut feed = Feed::default();
    feed.authored(&mut p, T0, Author::Human, set(1, Some(2), 1, DONE));
    feed.authored(
        &mut p,
        T0 + 1,
        Author::Human,
        set(2, Some(1), 1, TaskState::Pending),
    );
    feed.authored(&mut p, T0 + 2, Author::Human, set(3, Some(2), 1, DONE));
    let tree = p.tree();
    let mut seen = Vec::new();
    fn walk(n: &PlanNode<'_>, seen: &mut Vec<TaskKey>) {
        if let PlanNode::Task { key, children, .. } = n {
            seen.push(**key);
            children.iter().for_each(|c| walk(c, seen));
        }
    }
    tree.roots.iter().for_each(|n| walk(n, &mut seen));
    seen.sort();
    assert_eq!(seen, vec![task(1), task(2), task(3)]);
    let share = p.share().unwrap().get();
    assert!((0.0..=1.0).contains(&share), "{share}");
}

#[test]
fn activity_follows_the_agents_own_stream() {
    let mut p = Progress::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    let now = |p: &Progress| {
        p.activities()
            .map(|(r, a)| (*r, a.clone()))
            .collect::<Vec<_>>()
    };

    feed.authored(&mut p, T0, Author::Human, agent_requested(1));
    feed.authored(&mut p, T0 + 1, Author::Host, started(1));
    assert_eq!(
        now(&p),
        vec![(
            run(1),
            Activity::Starting {
                since: UnixMillis(T0 + 1)
            }
        )]
    );

    let (call_fact, _) = feed.agent(&mut p, &src, T0 + 2, call("t1", "Bash"));
    assert_eq!(
        now(&p),
        vec![(
            run(1),
            Activity::Tool {
                name: ToolName("Bash".into()),
                since: UnixMillis(T0 + 2),
                call: call_fact
            }
        )]
    );
    let wait = AgentWhat::PermissionWait {
        asked: Some(asked("Bash", "{}")),
    };
    feed.agent(&mut p, &hook(run(1)), T0 + 3, wait);
    assert_eq!(
        now(&p)[0].1,
        Activity::AwaitingHuman {
            since: UnixMillis(T0 + 3),
            why: WaitReason::Permission {
                asked: Some(asked("Bash", "{}")),
                prompts: 1
            }
        }
    );
    feed.agent(&mut p, &src, T0 + 4, result("t1", false));
    assert_eq!(
        now(&p)[0].1,
        Activity::Thinking {
            since: UnixMillis(T0 + 4)
        }
    );
    feed.agent(&mut p, &src, T0 + 5, reply("done"));
    assert_eq!(
        now(&p)[0].1,
        Activity::Writing {
            since: UnixMillis(T0 + 5)
        }
    );
    let usage = AgentWhat::Usage {
        message: None,
        usage: TokenUsage::default(),
    };
    assert!(!feed.agent(&mut p, &src, T0 + 6, usage).1);
    let end = AgentWhat::TurnEnded {
        stop_reason: Some("end_turn".into()),
    };
    feed.agent(&mut p, &src, T0 + 7, end);
    assert_eq!(
        now(&p)[0].1,
        Activity::AwaitingHuman {
            since: UnixMillis(T0 + 7),
            why: WaitReason::TurnEnded
        }
    );
    feed.authored(&mut p, T0 + 8, Author::Host, finished(1, 3));
    let exited = Activity::Exited {
        at: UnixMillis(T0 + 8),
        ok: false,
    };
    assert_eq!(now(&p)[0].1, exited);
    // The tailer may flush the transcript's last lines after the process exits.
    feed.agent(&mut p, &src, T0 + 9, reply("late"));
    assert_eq!(now(&p)[0].1, exited);
}

fn asked(name: &str, input_json: &str) -> AskedCall {
    AskedCall {
        name: ToolName(name.into()),
        input_json: input_json.into(),
    }
}

/// A running agent whose transcript and hooks arrive in any order.
struct Asking {
    p: Progress,
    feed: Feed,
}

impl Asking {
    fn new() -> Self {
        let mut a = Asking {
            p: Progress::default(),
            feed: Feed::default(),
        };
        a.feed
            .authored(&mut a.p, T0, Author::Human, agent_requested(1));
        a.feed.authored(&mut a.p, T0, Author::Host, started(1));
        a
    }
    fn ask(&mut self, at: i64, asked: Option<AskedCall>) {
        let wait = AgentWhat::PermissionWait { asked };
        self.feed.agent(&mut self.p, &hook(run(1)), T0 + at, wait);
    }
    fn says(&mut self, at: i64, what: AgentWhat) {
        self.feed
            .agent(&mut self.p, &transcript(run(1)), T0 + at, what);
    }
    fn calls(&mut self, at: i64, id: &str, name: &str, input: &str) {
        let what = AgentWhat::ToolCall {
            call: argus_core::ids::ToolCallId(id.into()),
            name: ToolName(name.into()),
            input_json: input.into(),
            touches: Vec::new(),
        };
        self.says(at, what);
    }
    /// When the oldest prompt appeared, what the one on screen asks, and how many wait.
    fn waits(&self) -> Option<(i64, Option<String>, u32)> {
        match self.p.activities().next().unwrap().1 {
            Activity::AwaitingHuman {
                since,
                why: WaitReason::Permission { asked, prompts },
            } => {
                let asked = asked.as_ref().map(|a| a.input_json.clone());
                Some((since.0 - T0, asked, *prompts))
            }
            _ => None,
        }
    }
}

const A: &str = r#"{"command":"a"}"#;
const B: &str = r#"{"command":"b"}"#;

/// Claude's hook reports a prompt before its transcript has the call (seen on 2.1.329),
/// so records written before the prompt still arrive after it.
#[test]
fn a_permission_prompt_outlasts_records_that_arrive_late() {
    let mut a = Asking::new();
    a.ask(10, Some(asked("Bash", A)));
    let waiting = Some((10, Some(A.to_owned()), 1));
    a.says(8, reply("I will run it"));
    a.calls(9, "t1", "Bash", A);
    assert_eq!(a.waits(), waiting);
    // Parts of the same answer, or another call that needs no permission.
    a.calls(11, "t2", "Read", "{}");
    a.says(12, result("t2", false));
    assert_eq!(a.waits(), waiting);
    // A turn that ended earlier did not end this prompt.
    let ended = || AgentWhat::TurnEnded { stop_reason: None };
    a.says(5, ended());
    assert_eq!(a.waits(), waiting);

    a.says(20, result("t1", false));
    assert_eq!(a.waits(), None, "its own result means it was answered");
    assert!(matches!(
        a.p.activities().next().unwrap().1,
        Activity::Thinking { since } if *since == UnixMillis(T0 + 20)
    ));
}

#[test]
fn an_earlier_run_of_the_same_command_does_not_answer_a_new_prompt() {
    let mut a = Asking::new();
    a.calls(1, "t1", "Bash", A);
    a.ask(10, Some(asked("Bash", A)));
    a.says(9, result("t1", false));
    a.calls(10, "t2", "Bash", A);
    assert_eq!(a.waits(), Some((10, Some(A.to_owned()), 1)));
    a.says(11, result("t2", true));
    assert_eq!(a.waits(), None);
}

/// With two prompts waiting, argus cannot know which one is on screen: naming a command
/// could make the human approve the other one.
#[test]
fn several_permission_prompts_name_no_call_until_one_is_left() {
    let mut a = Asking::new();
    a.calls(1, "ta", "Bash", A);
    a.calls(2, "tb", "Bash", B);
    a.ask(10, Some(asked("Bash", A)));
    a.ask(11, Some(asked("Bash", B)));
    assert_eq!(a.waits(), Some((10, None, 2)));
    assert_eq!(a.p.permission(&run(1)), Some((UnixMillis(T0 + 10), None)));
    a.says(12, result("ta", false));
    assert_eq!(a.waits(), Some((11, Some(B.to_owned()), 1)));
    assert_eq!(
        a.p.permission(&run(1)),
        Some((UnixMillis(T0 + 11), Some(&asked("Bash", B))))
    );
}

/// Only an equal call answers a prompt. A guess could leave the wrong one named.
#[test]
fn a_result_of_a_different_call_answers_no_prompt() {
    let mut a = Asking::new();
    a.calls(1, "t1", "Bash", r#"{"command":"a","timeout":5}"#);
    a.ask(10, Some(asked("Bash", A)));
    a.says(11, result("t1", false));
    a.says(11, result("unknown", false));
    // The same input, but for another tool.
    a.calls(11, "t2", "Monitor", A);
    a.says(11, result("t2", false));
    assert_eq!(a.waits(), Some((10, Some(A.to_owned()), 1)));
    a.says(12, AgentWhat::TurnEnded { stop_reason: None });
    assert_eq!(a.waits(), None, "no prompt is left when the turn is over");
}

#[test]
fn the_order_of_input_fields_does_not_matter() {
    let mut a = Asking::new();
    a.calls(1, "t1", "Bash", r#"{"x":{"c":1,"d":[1,2]},"y":2}"#);
    a.ask(10, Some(asked("Bash", r#"{"y":2,"x":{"d":[1,2],"c":1}}"#)));
    a.says(11, result("t1", false));
    assert_eq!(a.waits(), None);
}

/// `Notification` comes about six seconds after the prompt and says nothing about it. It
/// matters only for a prompt argus was told nothing else about.
#[test]
fn a_notification_neither_renames_nor_renumbers_a_known_prompt() {
    let mut a = Asking::new();
    a.ask(10, Some(asked("Bash", A)));
    a.ask(16, None);
    assert_eq!(a.waits(), Some((10, Some(A.to_owned()), 1)));

    let mut a = Asking::new();
    a.calls(1, "t1", "Bash", A);
    a.ask(16, None);
    a.ask(17, None);
    assert_eq!(a.waits(), Some((16, None, 1)));
    a.says(18, result("t1", false));
    assert_eq!(a.waits(), Some((16, None, 1)), "any call may be running");
    a.ask(19, Some(asked("Bash", B)));
    assert_eq!(a.waits(), Some((16, None, 2)));
    a.says(20, AgentWhat::Interrupted);
    assert_eq!(a.waits(), None);
}

#[test]
fn a_subagents_end_leaves_the_prompt_and_a_stopped_turn_waits_for_the_human() {
    let mut a = Asking::new();
    a.ask(10, Some(asked("Bash", A)));
    let src = transcript(run(1));
    for (at, what) in [
        (11, AgentWhat::TurnEnded { stop_reason: None }),
        (12, AgentWhat::Interrupted),
        (13, prompt("do a part of it")),
    ] {
        a.feed
            .record(&mut a.p, &src, T0 + at, "side", None, true, what);
        assert_eq!(a.waits(), Some((10, Some(A.to_owned()), 1)), "{at}");
    }
    a.says(20, AgentWhat::Interrupted);
    assert_eq!(
        a.p.activities().next().unwrap().1,
        &Activity::AwaitingHuman {
            since: UnixMillis(T0 + 20),
            why: WaitReason::Interrupted
        }
    );
    assert_eq!(a.p.permission(&run(1)), None);

    // An attempt that ended asks for nothing, and neither does the next one.
    a.ask(30, Some(asked("Bash", A)));
    a.feed
        .authored(&mut a.p, T0 + 31, Author::Host, finished(1, 0));
    assert_eq!(a.waits(), None);
    a.feed.authored(&mut a.p, T0 + 32, Author::Host, started(1));
    a.says(33, reply("again"));
    assert_eq!(a.waits(), None);
}

#[test]
fn only_agent_runs_have_activity() {
    let mut p = Progress::default();
    let mut feed = Feed::default();
    feed.authored(
        &mut p,
        T0,
        Author::Human,
        Event::RunRequested {
            run: run(2),
            purpose: RunPurpose::Import {
                transcript: PathBuf::from("/h/old.jsonl"),
                cli: AgentCli::Claude,
            },
        },
    );
    feed.authored(&mut p, T0 + 1, Author::Host, started(2));
    feed.agent(&mut p, &transcript(run(2)), T0 + 2, reply("from 2025"));
    feed.agent(
        &mut p,
        &transcript(run(2)),
        T0 + 3,
        todo(&[("old", PlanStatus::Completed)]),
    );
    assert_eq!(p.activities().count(), 0);
    // The imported plan still counts toward progress.
    assert_eq!(p.share().unwrap().get(), 1.0);
}

#[test]
fn plan_staleness_counts_tool_calls_since_the_plan_last_changed() {
    let mut p = Progress::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut p, T0, Author::Human, agent_requested(1));
    feed.agent(&mut p, &src, T0 + 1, call("a", "Read"));
    feed.agent(&mut p, &src, T0 + 2, call("b", "Read"));
    assert_eq!(p.staleness().collect::<Vec<_>>(), vec![(&run(1), 2)]);
    feed.agent(&mut p, &src, T0 + 3, todo(&[("x", PlanStatus::Pending)]));
    feed.agent(&mut p, &src, T0 + 4, call("c", "Read"));
    assert_eq!(p.staleness().collect::<Vec<_>>(), vec![(&run(1), 1)]);
}

// ---------------------------------------------------------------- runs

fn snapshot_requested(n: u128) -> Event {
    Event::RunRequested {
        run: run(n),
        purpose: RunPurpose::Snapshot { after: None },
    }
}

fn attempt_started(n: u128, attempt: u16) -> Event {
    Event::RunStarted {
        run: run(n),
        attempt: Attempt(attempt),
        pid: Some(4242),
    }
}

fn attempt_finished(n: u128, attempt: u16, outcome: RunOutcome) -> Event {
    Event::RunFinished {
        run: run(n),
        attempt: Attempt(attempt),
        outcome,
    }
}

fn live(runs: &[u128]) -> std::collections::BTreeSet<RunId> {
    runs.iter().map(|n| run(*n)).collect()
}

#[test]
fn a_requested_run_is_due_to_start_until_it_starts() {
    let mut r = Runs::default();
    let mut feed = Feed::default();
    feed.authored(&mut r, T0, Author::Human, agent_requested(1));
    let state = r.get(&run(1)).unwrap();
    assert_eq!(state.requested_by, Author::Human);
    assert_eq!(state.requested_at, UnixMillis(T0));
    assert_eq!(
        r.due(&live(&[])),
        vec![Due::Start {
            run: run(1),
            attempt: Attempt(0)
        }]
    );
    // The host is already starting it.
    assert_eq!(r.due(&live(&[1])), vec![]);

    feed.authored(&mut r, T0 + 1, Author::Host, attempt_started(1, 0));
    assert_eq!(r.due(&live(&[1])), vec![]);
    feed.authored(
        &mut r,
        T0 + 2,
        Author::Host,
        attempt_finished(1, 0, RunOutcome::Exited { code: 0 }),
    );
    assert_eq!(r.due(&live(&[])), vec![]);
    let attempt = &r.get(&run(1)).unwrap().attempts[0];
    assert_eq!(attempt.pid, Some(4242));
    assert_eq!(
        attempt.finished,
        Some((UnixMillis(T0 + 2), RunOutcome::Exited { code: 0 }))
    );
}

#[test]
fn a_host_crash_abandons_the_attempt_and_retries_only_what_is_safe() {
    let mut r = Runs::default();
    let mut feed = Feed::default();
    feed.authored(&mut r, T0, Author::Human, agent_requested(1));
    feed.authored(&mut r, T0, Author::Policy, snapshot_requested(2));
    feed.authored(&mut r, T0 + 1, Author::Host, attempt_started(1, 0));
    feed.authored(&mut r, T0 + 1, Author::Host, attempt_started(2, 0));
    // After a restart nothing is live.
    assert_eq!(
        r.due(&live(&[])),
        vec![
            Due::Abandon {
                run: run(1),
                attempt: Attempt(0)
            },
            Due::Abandon {
                run: run(2),
                attempt: Attempt(0)
            },
        ]
    );
    feed.authored(
        &mut r,
        T0 + 2,
        Author::Host,
        attempt_finished(1, 0, RunOutcome::Abandoned),
    );
    feed.authored(
        &mut r,
        T0 + 2,
        Author::Host,
        attempt_finished(2, 0, RunOutcome::Abandoned),
    );
    // The agent has conversational state and waits for a human; the snapshot retries.
    assert_eq!(
        r.due(&live(&[])),
        vec![Due::Start {
            run: run(2),
            attempt: Attempt(1)
        }]
    );
}

#[test]
fn retries_stop_after_the_last_attempt() {
    let mut r = Runs::default();
    let mut feed = Feed::default();
    feed.authored(&mut r, T0, Author::Policy, snapshot_requested(2));
    for a in 0..MAX_ATTEMPTS {
        feed.authored(&mut r, T0 + 1, Author::Host, attempt_started(2, a));
        feed.authored(
            &mut r,
            T0 + 2,
            Author::Host,
            attempt_finished(2, a, RunOutcome::Abandoned),
        );
    }
    assert_eq!(
        r.get(&run(2)).unwrap().attempts.len(),
        usize::from(MAX_ATTEMPTS)
    );
    assert_eq!(r.due(&live(&[])), vec![]);
}

#[test]
fn a_cancel_kills_a_live_run_and_keeps_an_unstarted_one_from_starting() {
    let mut r = Runs::default();
    let mut feed = Feed::default();
    feed.authored(&mut r, T0, Author::Human, agent_requested(1));
    feed.authored(&mut r, T0, Author::Human, agent_requested(3));
    feed.authored(&mut r, T0 + 1, Author::Host, attempt_started(1, 0));
    feed.authored(
        &mut r,
        T0 + 2,
        Author::Human,
        Event::RunCancelRequested { run: run(1) },
    );
    feed.authored(
        &mut r,
        T0 + 2,
        Author::Human,
        Event::RunCancelRequested { run: run(3) },
    );
    assert!(r.get(&run(1)).unwrap().cancel_requested);
    assert_eq!(r.due(&live(&[1])), vec![Due::Kill { run: run(1) }]);
    let killed = RunOutcome::Killed {
        signal: 15,
        cancelled: true,
    };
    feed.authored(&mut r, T0 + 3, Author::Host, attempt_finished(1, 0, killed));
    assert_eq!(r.due(&live(&[])), vec![]);
}

#[test]
fn an_open_lease_without_a_live_run_is_released() {
    use argus_core::event::{DevicePlatform, LeaseEnd, LeaseProvider};
    use argus_core::ids::LeaseId;
    let mut r = Runs::default();
    let mut feed = Feed::default();
    let lease = LeaseId(Id128(7));
    feed.authored(&mut r, T0, Author::Policy, snapshot_requested(2));
    feed.authored(&mut r, T0 + 1, Author::Host, attempt_started(2, 0));
    feed.authored(
        &mut r,
        T0 + 2,
        Author::Host,
        Event::LeaseOpened {
            lease,
            run: run(2),
            attempt: Attempt(0),
            provider: LeaseProvider::EasSimulator {
                platform: DevicePlatform::Ios,
            },
            name: "argus-2-0".into(),
        },
    );
    feed.authored(
        &mut r,
        T0 + 3,
        Author::Host,
        Event::LeaseBound {
            lease,
            remote_id: "sim-1".into(),
            preview_url: Some("https://example.invalid/p".into()),
        },
    );
    assert_eq!(r.due(&live(&[2])), vec![]);
    assert_eq!(r.unclosed_leases().count(), 1);
    assert_eq!(r.lease(&lease).unwrap().remote_id.as_deref(), Some("sim-1"));
    assert!(r.due(&live(&[])).contains(&Due::Release { lease }));

    feed.authored(
        &mut r,
        T0 + 4,
        Author::Host,
        Event::LeaseClosed {
            lease,
            how: LeaseEnd::Stopped,
        },
    );
    assert_eq!(r.unclosed_leases().count(), 0);
    assert!(!r.due(&live(&[])).contains(&Due::Release { lease }));
}

#[test]
fn artifacts_and_the_latest_agent_are_kept_per_run() {
    use argus_core::ids::BlobId;
    let mut r = Runs::default();
    let mut feed = Feed::default();
    assert!(r.latest_agent().is_none());
    feed.authored(&mut r, T0, Author::Human, agent_requested(1));
    feed.authored(&mut r, T0 + 1, Author::Policy, snapshot_requested(2));
    feed.authored(&mut r, T0 + 2, Author::Human, agent_requested(3));
    feed.authored(&mut r, T0 + 3, Author::Policy, snapshot_requested(4));
    // Request order, not id order, decides.
    assert_eq!(r.latest_agent().map(|(id, _)| *id), Some(run(3)));

    let (fact, changed) = feed.authored(
        &mut r,
        T0 + 4,
        Author::Host,
        Event::ArtifactCaptured {
            run: run(2),
            attempt: Attempt(0),
            blob: BlobId([1; 32]),
            name: "screen.png".into(),
            media_type: "image/png".into(),
            len: 10,
        },
    );
    assert!(changed);
    let artifacts = &r.get(&run(2)).unwrap().artifacts;
    assert_eq!(artifacts.len(), 1);
    assert_eq!(
        (artifacts[0].name.as_str(), &artifacts[0].fact),
        ("screen.png", &fact)
    );
    // Events that are not about runs change nothing here.
    assert!(
        !feed
            .authored(&mut r, T0 + 5, Author::Human, set(1, None, 1, DONE))
            .1
    );
}

// ---------------------------------------------------------------- transcript

fn job_opened(worktree: &str) -> Event {
    use argus_core::event::{JobInfo, JobOrigin};
    use argus_core::ids::{GitOid, JobId};
    Event::JobOpened(JobInfo {
        job: JobId(Id128(1)),
        title: "fix the gate".into(),
        repo: PathBuf::from("/w/argus"),
        base: GitOid::parse(&"b".repeat(40)).unwrap(),
        target: "main".into(),
        worktree: PathBuf::from(worktree),
        group: None,
        origin: JobOrigin::Launched,
    })
}

fn prompt(text: &str) -> AgentWhat {
    AgentWhat::Prompt { text: text.into() }
}

fn keys(thread: Vec<&argus_core::ids::RecordKey>) -> Vec<&str> {
    thread.into_iter().map(|k| k.0.as_str()).collect()
}

#[test]
fn a_thread_runs_from_the_root_to_the_runs_latest_record() {
    use argus_core::views::transcript::Transcript;
    let mut t = Transcript::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.record(&mut t, &src, T0, "u1", None, false, prompt("fix the gate"));
    // One assistant record decodes to several facts: they belong to one node.
    feed.record(
        &mut t,
        &src,
        T0 + 1,
        "a1",
        Some("u1"),
        false,
        reply("looking"),
    );
    let (end, _) = feed.record(
        &mut t,
        &src,
        T0 + 1,
        "a1",
        Some("u1"),
        false,
        AgentWhat::TurnEnded {
            stop_reason: Some("end_turn".into()),
        },
    );
    // A subagent's records are not the main thread's leaf.
    feed.record(
        &mut t,
        &src,
        T0 + 2,
        "s1",
        Some("a1"),
        true,
        prompt("subtask"),
    );
    assert_eq!(keys(t.thread(&run(1), None)), vec!["u1", "a1"]);
    assert_eq!(
        keys(t.thread(&run(1), Some(&argus_core::ids::RecordKey("s1".into())))),
        vec!["u1", "a1", "s1"]
    );
    assert_eq!(t.latest_turn_end(&run(1)), Some(&end));
    assert!(t.thread(&run(9), None).is_empty());
}

#[test]
fn a_rewind_is_a_branch_point_and_parallel_tool_calls_are_not() {
    use argus_core::views::transcript::Transcript;
    let mut t = Transcript::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.record(&mut t, &src, T0, "u1", None, false, prompt("go"));
    // Two tool calls in one message: the second call and the first result share a parent.
    feed.record(
        &mut t,
        &src,
        T0 + 1,
        "a1",
        Some("u1"),
        false,
        call("t1", "Read"),
    );
    feed.record(
        &mut t,
        &src,
        T0 + 2,
        "a2",
        Some("a1"),
        false,
        call("t2", "Read"),
    );
    feed.record(
        &mut t,
        &src,
        T0 + 3,
        "r1",
        Some("a1"),
        false,
        result("t1", false),
    );
    feed.record(
        &mut t,
        &src,
        T0 + 4,
        "r2",
        Some("a2"),
        false,
        result("t2", false),
    );
    assert!(t.branch_points().is_empty());
    // The human rewinds to `r2` and asks twice.
    feed.record(
        &mut t,
        &src,
        T0 + 5,
        "u2",
        Some("r2"),
        false,
        prompt("first try"),
    );
    feed.record(
        &mut t,
        &src,
        T0 + 6,
        "u3",
        Some("r2"),
        false,
        prompt("second try"),
    );
    let points: Vec<_> = t
        .branch_points()
        .into_iter()
        .map(|k| k.0.as_str())
        .collect();
    assert_eq!(points, vec!["r2"]);
    assert_eq!(
        keys(t.thread(&run(1), None)),
        vec!["u1", "a1", "a2", "r2", "u3"]
    );
}

#[test]
fn a_parent_loop_in_a_transcript_ends_the_thread() {
    use argus_core::views::transcript::Transcript;
    let mut t = Transcript::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.record(&mut t, &src, T0, "x", Some("y"), false, prompt("a"));
    feed.record(&mut t, &src, T0 + 1, "y", Some("x"), false, prompt("b"));
    let thread = keys(t.thread(&run(1), None));
    assert_eq!(thread, vec!["x", "y"]);
}

#[test]
fn edits_inside_the_worktree_are_kept_in_stamp_order() {
    use argus_core::source::{FileTouch, TouchHow};
    use argus_core::views::transcript::{EditHow, Transcript};
    let mut t = Transcript::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut t, T0, Author::Host, job_opened("/w/jobs/1"));
    let edit = |touches: Vec<FileTouch>| AgentWhat::ToolCall {
        call: argus_core::ids::ToolCallId("t".into()),
        name: ToolName("Edit".into()),
        input_json: "{}".into(),
        touches,
    };
    let touch = |path: &str, how: TouchHow| FileTouch {
        path: path.into(),
        how,
    };
    feed.record(
        &mut t,
        &src,
        T0 + 1,
        "a1",
        None,
        false,
        edit(vec![
            touch("/w/jobs/1/tools/gate", TouchHow::Inserted(vec![7, 8])),
            touch("/etc/hosts", TouchHow::Shell),
        ]),
    );
    let first = feed.last_stamp();
    feed.record(
        &mut t,
        &src,
        T0 + 2,
        "a2",
        None,
        false,
        edit(vec![touch("src/lib.rs", TouchHow::Shell)]),
    );
    let second = feed.last_stamp();

    let all = t.edits_between(None, second);
    let paths: Vec<_> = all.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths, vec!["tools/gate", "src/lib.rs"]);
    assert!(matches!(&all[0].how, EditHow::Structured { inserted } if inserted == &vec![7, 8]));
    assert!(matches!(all[1].how, EditHow::Shell));
    assert_eq!(all[0].run, run(1));
    // A revision window is `(after, until]`.
    assert_eq!(t.edits_between(Some(first), second).len(), 1);
    assert_eq!(t.edits_between(None, first).len(), 1);
}

// ---------------------------------------------------------------- stats

#[test]
fn stats_count_per_run_and_hour_and_never_double_count_usage() {
    use argus_core::period::HourBucket;
    use argus_core::views::stats::JobStats;
    let mut s = JobStats::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut s, T0, Author::Host, job_opened("/w/jobs/1"));
    feed.authored(&mut s, T0, Author::Human, agent_requested(1));
    feed.agent(&mut s, &src, T0 + 1, prompt("go"));
    let usage = |message: &str, input, output| AgentWhat::Usage {
        message: Some(message.into()),
        usage: TokenUsage {
            input,
            output,
            cache_read: 100,
            cache_write: 10,
        },
    };
    // Claude Code repeats a message's usage per content block, growing while it streams.
    feed.agent(&mut s, &src, T0 + 2, usage("msg_1", 5, 1));
    feed.agent(&mut s, &src, T0 + 3, usage("msg_1", 5, 40));
    feed.agent(&mut s, &src, T0 + 4, usage("msg_2", 7, 2));
    feed.agent(
        &mut s,
        &src,
        T0 + 5,
        AgentWhat::Reply {
            text: "done".into(),
            model: Some(argus_core::ids::ModelId("claude-opus-5-5".into())),
        },
    );
    feed.agent(&mut s, &src, T0 + 6, call("t1", "Bash"));
    feed.agent(&mut s, &src, T0 + 7, result("t1", true));
    feed.agent(&mut s, &src, T0 + 3_600_000, call("t2", "Bash"));
    let wait = AgentWhat::PermissionWait {
        asked: Some(asked("Bash", "{}")),
    };
    feed.agent(&mut s, &hook(run(1)), T0 + 3_600_001, wait);
    // The same prompt again, as `Notification` reports it, and keys argus pressed itself.
    let again = AgentWhat::PermissionWait { asked: None };
    feed.agent(&mut s, &hook(run(1)), T0 + 3_600_001, again);
    let pressed = Event::RunInput {
        input: argus_core::ids::InputId(Id128(9)),
        run: run(1),
        bytes: b"\r".to_vec(),
    };
    feed.authored(&mut s, T0 + 3_600_001, Author::Host, pressed);
    let input = Event::RunInput {
        input: argus_core::ids::InputId(Id128(1)),
        run: run(1),
        bytes: b"y\n".to_vec(),
    };
    feed.authored(&mut s, T0 + 3_600_002, Author::Human, input);

    assert_eq!(s.job, Some(argus_core::ids::JobId(Id128(1))));
    let r = &s.runs[&run(1)];
    assert_eq!(r.cli, Some(AgentCli::Claude));
    assert_eq!(
        r.models.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(),
        vec!["claude-opus-5-5"]
    );
    let bash = ToolName("Bash".into());
    assert_eq!(r.tools[&HourBucket::of(UnixMillis(T0))][&bash], 1);
    assert_eq!(
        r.tools[&HourBucket::of(UnixMillis(T0 + 3_600_000))][&bash],
        1
    );
    let first = r.hours[&HourBucket::of(UnixMillis(T0))];
    assert_eq!(
        (
            first.prompts,
            first.replies,
            first.tool_calls,
            first.tool_errors
        ),
        (1, 1, 1, 1)
    );
    assert_eq!((first.input_tokens, first.output_tokens), (12, 42));
    assert_eq!(
        (first.cache_read_tokens, first.cache_write_tokens),
        (200, 20)
    );
    let second = r.hours[&HourBucket::of(UnixMillis(T0 + 3_600_000))];
    assert_eq!((second.tool_calls, second.human_inputs), (1, 2));
}

/// Two jobs: a Claude run with a model and two tools, and a Codex run that worked past
/// midnight JST (15:00 UTC).
fn two_jobs() -> argus_core::views::stats::Analytics {
    use argus_core::event::AgentLaunch;
    use argus_core::ids::JobId;
    use argus_core::views::stats::{Analytics, JobStats};
    let mut one = JobStats::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut one, T0, Author::Human, agent_requested(1));
    feed.agent(&mut one, &src, T0 + 1, prompt("go"));
    feed.agent(
        &mut one,
        &src,
        T0 + 2,
        AgentWhat::Reply {
            text: "ok".into(),
            model: Some(argus_core::ids::ModelId("opus".into())),
        },
    );
    feed.agent(&mut one, &src, T0 + 3, call("t1", "Bash"));
    feed.agent(&mut one, &src, T0 + 3_600_000, call("t2", "Read"));

    let mut two = JobStats::default();
    let mut feed = Feed::default();
    let codex = Event::RunRequested {
        run: run(2),
        purpose: RunPurpose::Agent(AgentLaunch {
            cli: AgentCli::Codex,
            model: None,
            prompt: "go".into(),
            resume: None,
        }),
    };
    feed.authored(&mut two, T0, Author::Human, codex);
    feed.agent(
        &mut two,
        &transcript(run(2)),
        T0 + 12 * 3_600_000,
        prompt("late"),
    );
    Analytics {
        jobs: [(JobId(Id128(1)), one), (JobId(Id128(2)), two)].into(),
    }
}

#[test]
fn a_slice_groups_the_hours_inside_a_period_by_agent_model_job_day_or_tool() {
    use argus_core::period::{Period, UtcOffset};
    use argus_core::views::stats::{GroupBy, Row};
    let a = two_jobs();
    let jst = UtcOffset { minutes: 540 };
    let all = Period {
        from: UnixMillis(T0 - 3 * 3_600_000),
        to: UnixMillis(T0 + 24 * 3_600_000),
    };
    let keyed = |rows: Vec<Row>| -> Vec<(String, u64, u64, u32)> {
        rows.into_iter()
            .map(|r| (r.key, r.counters.prompts, r.counters.tool_calls, r.runs))
            .collect()
    };
    assert_eq!(
        keyed(a.slice(&all, GroupBy::Agent, jst)),
        vec![("claude".into(), 1, 2, 1), ("codex".into(), 1, 0, 1)]
    );
    assert_eq!(
        keyed(a.slice(&all, GroupBy::Model, jst)),
        vec![("opus".into(), 1, 2, 1), ("unknown".into(), 1, 0, 1)]
    );
    assert_eq!(
        keyed(a.slice(&all, GroupBy::Job, jst)),
        vec![
            (Id128(1).to_string(), 1, 2, 1),
            (Id128(2).to_string(), 1, 0, 1)
        ]
    );
    assert_eq!(
        keyed(a.slice(&all, GroupBy::Day, jst)),
        vec![
            ("2026-10-24".into(), 1, 2, 1),
            ("2026-10-25".into(), 1, 0, 1)
        ]
    );
    let utc = UtcOffset { minutes: 0 };
    assert_eq!(
        keyed(a.slice(&all, GroupBy::Day, utc)),
        vec![("2026-10-24".into(), 2, 2, 2)]
    );
    assert_eq!(
        keyed(a.slice(&all, GroupBy::Tool, jst)),
        vec![("Bash".into(), 0, 1, 1), ("Read".into(), 0, 1, 1)]
    );

    let first_hour = Period {
        from: UnixMillis(T0),
        to: UnixMillis(T0 + 3_600_000),
    };
    assert_eq!(
        keyed(a.slice(&first_hour, GroupBy::Tool, jst)),
        vec![("Bash".into(), 0, 1, 1)]
    );
    assert_eq!(
        keyed(a.slice(&first_hour, GroupBy::Agent, jst)),
        vec![("claude".into(), 1, 1, 1)],
        "a run with nothing in the period is not counted"
    );
}

#[test]
fn a_usage_update_that_arrives_an_hour_later_stays_in_its_messages_hour() {
    use argus_core::period::HourBucket;
    use argus_core::views::stats::JobStats;
    let mut s = JobStats::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    let usage = |output| AgentWhat::Usage {
        message: Some("msg_1".into()),
        usage: TokenUsage {
            output,
            ..TokenUsage::default()
        },
    };
    feed.agent(&mut s, &src, T0 + 3_599_999, usage(3));
    feed.agent(&mut s, &src, T0 + 3_600_000, usage(9));
    let r = &s.runs[&run(1)];
    assert_eq!(r.hours[&HourBucket::of(UnixMillis(T0))].output_tokens, 9);
    assert_eq!(
        r.hours
            .get(&HourBucket::of(UnixMillis(T0 + 3_600_000)))
            .map_or(0, |c| c.output_tokens),
        0
    );
}

// ---------------------------------------------------------------- timeline, found by mutation testing

#[test]
fn buckets_count_replies_and_typed_input_per_lane_and_span_four_hours_at_the_widest() {
    let mut tl = Timeline::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.authored(&mut tl, T0, Author::Human, agent_requested(1));
    feed.agent(&mut tl, &src, T0 + 1, reply("one"));
    feed.agent(
        &mut tl,
        &src,
        T0 + 50 * 60_000,
        reply("two, at 03:50, still in the 00:00-04:00 window"),
    );
    let typed = Event::RunInput {
        input: argus_core::ids::InputId(Id128(1)),
        run: run(1),
        bytes: b"y\r".to_vec(),
    };
    feed.authored(&mut tl, T0 + 2, Author::Human, typed);
    let four = tl.buckets(BucketWidth::H4, UnixMillis(T0), UnixMillis(T0 + 1));
    assert_eq!(four.len(), 1);
    assert_eq!(
        four[0].window.end().0 - four[0].window.start.0,
        4 * 3_600_000
    );
    assert_eq!(four[0].counts[&Lane::Agent(run(1))].replies, 2);
    assert_eq!(four[0].counts[&Lane::Human].human_inputs, 1);
}

#[test]
fn a_range_ending_on_a_window_boundary_does_not_reach_into_the_next_window() {
    let mut tl = Timeline::default();
    let mut feed = Feed::default();
    let src = transcript(run(1));
    feed.agent(&mut tl, &src, T0 + 10, reply("first window"));
    feed.agent(&mut tl, &src, T0 + M15, reply("second window"));
    let fine = tl.buckets(BucketWidth::M15, UnixMillis(T0), UnixMillis(T0 + M15));
    assert_eq!(
        fine.iter()
            .map(|b| b.window.start.0 - T0)
            .collect::<Vec<_>>(),
        vec![0]
    );
}

#[test]
fn a_summary_of_the_window_after_the_range_is_not_included() {
    let mut tl = Timeline::default();
    let mut feed = Feed::default();
    let second = Window {
        width: BucketWidth::M15,
        start: UnixMillis(T0 + M15),
    };
    let requested = Event::RunRequested {
        run: run(9),
        purpose: RunPurpose::Summarize {
            window: second,
            llm: llm(),
        },
    };
    feed.authored(&mut tl, T0 + 2 * M15, Author::Policy, requested);
    let summary = AgentWhat::Result {
        text: "later".into(),
        is_error: false,
    };
    feed.agent(&mut tl, &headless(run(9)), T0 + 2 * M15 + 1, summary);
    let first = tl.buckets(BucketWidth::M15, UnixMillis(T0), UnixMillis(T0 + M15));
    assert!(first.is_empty(), "{first:?}");
    let both = tl.buckets(BucketWidth::M15, UnixMillis(T0), UnixMillis(T0 + 2 * M15));
    assert!(
        both.iter()
            .any(|b| b.window == second && b.summary.is_some())
    );
}

#[test]
fn a_window_that_ends_exactly_now_has_ended() {
    let mut tl = Timeline::default();
    let mut feed = Feed::default();
    feed.agent(&mut tl, &transcript(run(1)), T0 + 10, reply("a"));
    let window = Window {
        width: BucketWidth::M15,
        start: UnixMillis(T0),
    };
    assert_eq!(
        tl.unsummarized(BucketWidth::M15, UnixMillis(T0 + M15)),
        vec![window]
    );
    assert_eq!(
        tl.unsummarized(BucketWidth::M15, UnixMillis(T0 + M15 - 1)),
        vec![]
    );
}

#[test]
fn snapshots_check_errors_and_run_titles_are_items() {
    use argus_core::event::Snapshot;
    use argus_core::ids::GitOid;
    use argus_core::source::{LeanMessage, LeanSeverity, TlcMessage};
    let mut tl = Timeline::default();
    let mut feed = Feed::default();
    feed.authored(
        &mut tl,
        T0,
        Author::Policy,
        Event::RunRequested {
            run: run(2),
            purpose: RunPurpose::Snapshot { after: None },
        },
    );
    let snapshot = Snapshot {
        tree: GitOid::parse(&"1".repeat(40)).unwrap(),
        base: GitOid::parse(&"b".repeat(40)).unwrap(),
        previous: None,
        delta: Vec::new(),
        files: Vec::new(),
        withheld: Vec::new(),
    };
    feed.authored(
        &mut tl,
        T0 + 1,
        Author::Host,
        Event::RunFinished {
            run: run(2),
            attempt: Attempt(0),
            outcome: RunOutcome::Snapshot(snapshot),
        },
    );
    feed.authored(&mut tl, T0 + 2, Author::Host, finished(3, 3));
    let checker = source(
        run(4),
        argus_core::source::SourceKind::LeanText,
        argus_core::source::SourceOrigin::Stdout,
    );
    let lean = |severity| {
        Observation::Lean(LeanMessage {
            path: "P/A.lean".into(),
            line: 3,
            col: 1,
            severity,
            text: "unsolved goals\nn : Nat".into(),
        })
    };
    assert!(
        feed.observed(&mut tl, &checker, T0 + 3, lean(LeanSeverity::Error))
            .1
    );
    assert!(
        !feed
            .observed(&mut tl, &checker, T0 + 4, lean(LeanSeverity::Warning))
            .1
    );
    let tlc = |class| {
        Observation::Tlc(TlcMessage {
            code: 2110,
            class,
            text: "Invariant Tracked is violated.".into(),
        })
    };
    assert!(feed.observed(&mut tl, &checker, T0 + 5, tlc(1)).1);
    assert!(feed.observed(&mut tl, &checker, T0 + 6, tlc(2)).1);
    assert!(!feed.observed(&mut tl, &checker, T0 + 7, tlc(0)).1);

    let items: Vec<(String, String)> = tl
        .range(UnixMillis(T0), UnixMillis(T0 + 10))
        .map(|(_, _, i)| (format!("{:?}", i.kind), i.title.clone()))
        .collect();
    let titles = |kind: &str| {
        items
            .iter()
            .filter(|(k, _)| k == kind)
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        titles("RunLifecycle"),
        vec!["requested snapshot", "exited 3"]
    );
    assert_eq!(titles("Snapshot"), vec!["snapshot"]);
    assert_eq!(
        titles("Finding"),
        vec![
            "P/A.lean:3 unsolved goals",
            "Invariant Tracked is violated.",
            "Invariant Tracked is violated."
        ]
    );
}

// ---------------------------------------------------------------- runs, progress, found by mutation testing

#[test]
fn a_repeated_finish_cancel_or_lease_close_changes_nothing() {
    use argus_core::event::{DevicePlatform, LeaseEnd, LeaseProvider};
    use argus_core::ids::LeaseId;
    let mut r = Runs::default();
    let mut feed = Feed::default();
    feed.authored(&mut r, T0, Author::Human, agent_requested(1));
    feed.authored(&mut r, T0 + 1, Author::Host, started(1));
    assert!(
        feed.authored(&mut r, T0 + 2, Author::Host, finished(1, 0))
            .1
    );
    assert!(
        !feed
            .authored(&mut r, T0 + 3, Author::Host, finished(1, 7))
            .1
    );
    assert_eq!(
        r.get(&run(1)).unwrap().attempts[0].finished,
        Some((UnixMillis(T0 + 2), RunOutcome::Exited { code: 0 }))
    );

    assert!(
        feed.authored(
            &mut r,
            T0 + 4,
            Author::Human,
            Event::RunCancelRequested { run: run(1) }
        )
        .1
    );
    assert!(
        !feed
            .authored(
                &mut r,
                T0 + 5,
                Author::Human,
                Event::RunCancelRequested { run: run(1) }
            )
            .1
    );

    let lease = LeaseId(Id128(7));
    let opened = Event::LeaseOpened {
        lease,
        run: run(1),
        attempt: Attempt(0),
        provider: LeaseProvider::EasSimulator {
            platform: DevicePlatform::Ios,
        },
        name: "l".into(),
    };
    feed.authored(&mut r, T0 + 6, Author::Host, opened);
    assert!(
        feed.authored(
            &mut r,
            T0 + 7,
            Author::Host,
            Event::LeaseClosed {
                lease,
                how: LeaseEnd::Stopped
            }
        )
        .1
    );
    assert!(
        !feed
            .authored(
                &mut r,
                T0 + 8,
                Author::Host,
                Event::LeaseClosed {
                    lease,
                    how: LeaseEnd::Gone
                }
            )
            .1
    );
    assert_eq!(r.lease(&lease).unwrap().closed, Some(LeaseEnd::Stopped));
}

#[test]
fn one_agent_s_self_report_does_not_hide_another_agent_s_plan() {
    let mut p = Progress::default();
    let mut feed = Feed::default();
    feed.authored(&mut p, T0, Author::Human, agent_requested(1));
    feed.authored(&mut p, T0, Author::Human, agent_requested(2));
    feed.authored(&mut p, T0 + 1, Author::Agent(run(1)), set(1, None, 1, DONE));
    feed.agent(
        &mut p,
        &transcript(run(2)),
        T0 + 2,
        todo(&[("x", PlanStatus::Pending)]),
    );
    // Run 2's observed plan still counts; run 1 reported for itself only.
    assert_eq!(p.share().unwrap().get(), 0.5);
}

#[test]
fn only_agent_runs_show_what_they_are_doing() {
    let mut p = Progress::default();
    let mut feed = Feed::default();
    let snapshot = Event::RunRequested {
        run: run(2),
        purpose: RunPurpose::Snapshot { after: None },
    };
    feed.authored(&mut p, T0, Author::Policy, snapshot);
    feed.authored(&mut p, T0 + 1, Author::Host, started(2));
    assert!(
        !feed
            .authored(&mut p, T0 + 2, Author::Host, finished(2, 0))
            .1
    );
    assert_eq!(p.activities().count(), 0);
}

#[test]
fn the_runs_view_knows_the_job_it_belongs_to() {
    use argus_core::event::{JobInfo, JobOrigin};
    use argus_core::ids::{GitOid, JobId};
    let mut r = Runs::default();
    let mut feed = Feed::default();
    assert!(r.job().is_none());
    let info = JobInfo {
        job: JobId(Id128(1)),
        title: "fix the gate".into(),
        repo: PathBuf::from("/w/argus"),
        base: GitOid::parse(&"b".repeat(40)).unwrap(),
        target: "main".into(),
        worktree: PathBuf::from("/w/jobs/1"),
        group: None,
        origin: JobOrigin::Launched,
    };
    assert!(
        feed.authored(&mut r, T0, Author::Host, Event::JobOpened(info.clone()))
            .1
    );
    assert_eq!(r.job(), Some(&info));
}
