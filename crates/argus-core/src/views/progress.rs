//! How far along, and what is happening now.
//!
//! Plan sources, merged at read time (each kept separately, per actor):
//! - **Human plan**: `TaskSet` by `Author::Human`. If present, it is the job's skeleton.
//! - **Self-reported plan**: `TaskSet` by `Author::Agent(run)` via `argus task` / MCP.
//!   Needed for what observation cannot give: weights, blockers, results, attaching work
//!   under a human task. Optional.
//! - **Observed plan**: the agent's native plan tool (`TodoWrite`, `TaskCreate`/`TaskUpdate`)
//!   decoded from its transcript. Zero cooperation required; the default.
//!
//! Precedence per agent run (one rule, here only): self-reported tasks, when any exist,
//! replace the observed plan for that run in the share computation; the observed plan is
//! still listed. This avoids double counting when an agent uses both.
//!
//! Share (dsh-timeline semantics): leaf = 1 if Done else 0; node = sum over non-dropped
//! children of `weight / sum(weights) * share(child)`. Observed items weigh 1 each.
//!
//! Activity is derived from the tail of the agent's own stream, so it needs no self-report.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use argus_json::Json;

use crate::event::{Author, Event, RunOutcome, RunPurpose, TaskPatch, TaskState, Weight};
use crate::fact::{Fact, FactBody};
use crate::ids::*;
use crate::source::{
    AgentEvent, AgentWhat, AskedCall, Observation, PlanOp, PlanStatus, SourceFamily,
};
use crate::views::Projection;

/// Fraction done in `[0, 1]`. Display only, so `f64` is fine.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Share(f64);

impl Share {
    pub fn new(x: f64) -> Self {
        Share(x.clamp(0.0, 1.0))
    }
    pub fn get(self) -> f64 {
        self.0
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Activity {
    Starting {
        since: UnixMillis,
    },
    Thinking {
        since: UnixMillis,
    },
    Writing {
        since: UnixMillis,
    },
    Tool {
        name: ToolName,
        since: UnixMillis,
        call: FactId,
    },
    /// The agent waits for the human.
    AwaitingHuman {
        since: UnixMillis,
        why: WaitReason,
    },
    Exited {
        at: UnixMillis,
        ok: bool,
    },
}

#[derive(Clone, PartialEq, Debug)]
pub enum WaitReason {
    /// At one or more permission prompts. `asked` is the call the prompt on screen is
    /// about. It is `None` when argus cannot tell: the agent did not say, or several
    /// prompts wait and any of them may be the one on screen.
    Permission {
        asked: Option<AskedCall>,
        prompts: u32,
    },
    /// The turn ended (an answer, a question, or done).
    TurnEnded,
    /// The human stopped the turn; the agent waits to be told what to do instead.
    Interrupted,
}

impl Activity {
    /// When the agent last did anything (stall detection in `glance`).
    pub fn since(&self) -> UnixMillis {
        match self {
            Activity::Starting { since }
            | Activity::Thinking { since }
            | Activity::Writing { since }
            | Activity::Tool { since, .. }
            | Activity::AwaitingHuman { since, .. } => *since,
            Activity::Exited { at, .. } => *at,
        }
    }
}

/// The permission prompts one agent waits at, oldest first.
///
/// A prompt is reported by a hook, and answered when its call's result is in the
/// transcript. The two arrive in any order, so a record counts only if it was written
/// after the prompt appeared, and a hook has no call id, so only an equal name and input
/// tie a result to a prompt. Nothing here guesses: a prompt that is dropped too early
/// could leave another one named that is not on screen, and the human would approve a
/// command they did not read. One kept too long only takes the Allow button away.
#[derive(Default, Debug)]
struct Prompts {
    waiting: Vec<(UnixMillis, Option<AskedCall>)>,
    /// Calls without a result yet, to know what a result is of.
    calls: BTreeMap<ToolCallId, AskedCall>,
}

impl Prompts {
    fn observe(&mut self, at: UnixMillis, sidechain: bool, what: &AgentWhat) {
        match what {
            // An agent that says only that it asks may mean a prompt already known.
            AgentWhat::PermissionWait { asked } => {
                if asked.is_some() || self.waiting.is_empty() {
                    self.waiting.push((at, asked.clone()));
                }
            }
            AgentWhat::ToolCall {
                call,
                name,
                input_json,
                ..
            } => {
                let asked = AskedCall {
                    name: name.clone(),
                    input_json: input_json.clone(),
                };
                self.calls.insert(call.clone(), asked);
            }
            AgentWhat::ToolResult { call, .. } => {
                if let Some(done) = self.calls.remove(call)
                    && let Some(i) = self.waiting.iter().position(|(since, asked)| {
                        *since <= at && asked.as_ref().is_some_and(|a| same_call(a, &done))
                    })
                {
                    self.waiting.remove(i);
                }
            }
            // A subagent's turn can end while another call of the agent still asks.
            AgentWhat::TurnEnded { .. } | AgentWhat::Interrupted | AgentWhat::Prompt { .. }
                if !sidechain =>
            {
                self.waiting.retain(|(since, _)| *since > at);
            }
            _ => {}
        }
    }

    fn activity(&self) -> Option<Activity> {
        let (since, first) = self.waiting.first()?;
        Some(Activity::AwaitingHuman {
            since: *since,
            why: WaitReason::Permission {
                asked: first.clone().filter(|_| self.waiting.len() == 1),
                prompts: u32::try_from(self.waiting.len()).unwrap_or(u32::MAX),
            },
        })
    }
}

/// Whether two calls are of the same tool with the same input, whatever the order of the
/// input's fields. Input that is not JSON must be equal as text.
fn same_call(a: &AskedCall, b: &AskedCall) -> bool {
    fn same(a: &Json, b: &Json) -> bool {
        match (a, b) {
            (Json::Obj(x), Json::Obj(y)) => {
                x.len() == y.len()
                    && x.iter()
                        .all(|(k, v)| y.iter().any(|(l, w)| k == l && same(v, w)))
            }
            (Json::Arr(x), Json::Arr(y)) => {
                x.len() == y.len() && x.iter().zip(y).all(|(v, w)| same(v, w))
            }
            _ => a == b,
        }
    }
    let parse = |c: &AskedCall| argus_json::parse(c.input_json.as_bytes());
    a.name == b.name
        && (a.input_json == b.input_json
            || matches!((parse(a), parse(b)), (Ok(x), Ok(y)) if same(&x, &y)))
}

#[derive(Debug)]
pub struct TaskNode {
    pub parent: Option<TaskKey>,
    pub title: String,
    pub weight: Weight,
    pub state: TaskState,
    pub by: PlanAuthor,
    pub updated_at: UnixMillis,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlanAuthor {
    Human,
    Agent(RunId),
}

#[derive(Default, Debug)]
pub struct ObservedPlan {
    /// Agent task id (or zero-padded list position for `TodoWrite`, so keys sort in list
    /// order) -> (subject, status).
    pub items: BTreeMap<String, (String, PlanStatus)>,
    pub changed_at: Option<UnixMillis>,
}

#[derive(Default, Debug)]
pub struct Progress {
    tasks: BTreeMap<TaskKey, TaskNode>,
    observed: BTreeMap<RunId, ObservedPlan>,
    activity: BTreeMap<RunId, Activity>,
    prompts: BTreeMap<RunId, Prompts>,
    calls_since_plan_change: BTreeMap<RunId, u32>,
    /// Interactive agent runs. Only these have activity: an imported transcript is history.
    agents: BTreeSet<RunId>,
}

/// Read-time merged plan, for the UI tree.
#[derive(Debug)]
pub struct PlanTree<'a> {
    pub roots: Vec<PlanNode<'a>>,
}

#[derive(Debug)]
pub enum PlanNode<'a> {
    Task {
        key: &'a TaskKey,
        node: &'a TaskNode,
        share: Share,
        children: Vec<PlanNode<'a>>,
    },
    Observed {
        run: &'a RunId,
        plan: &'a ObservedPlan,
        share: Share,
        counted: bool,
    },
}

impl Progress {
    /// Tasks by key (a task whose parent is unknown or on a parent cycle is a root), then
    /// each run's observed plan.
    pub fn tree(&self) -> PlanTree<'_> {
        let mut children: BTreeMap<&TaskKey, Vec<&TaskKey>> = BTreeMap::new();
        let mut roots = Vec::new();
        for key in self.tasks.keys() {
            match self.effective_parent(key) {
                Some(parent) => children.entry(parent).or_default().push(key),
                None => roots.push(key),
            }
        }
        let mut nodes: Vec<PlanNode<'_>> = roots
            .into_iter()
            .map(|key| self.task_node(key, &children))
            .collect();
        nodes.extend(self.observed.iter().map(|(run, plan)| PlanNode::Observed {
            run,
            plan,
            share: plan.share().unwrap_or(Share::new(0.0)),
            counted: self.counts_observed(run, plan),
        }));
        PlanTree { roots: nodes }
    }

    pub fn task(&self, key: &TaskKey) -> Option<&TaskNode> {
        self.tasks.get(key)
    }

    /// The job's share: the weighted share of the top-level tasks and of every counted
    /// observed plan (weight 1 each). `None` with nothing to count: most agents never
    /// write a plan, and "no plan" must not read as "nothing done".
    pub fn share(&self) -> Option<Share> {
        let tree = self.tree();
        let parts = tree.roots.iter().filter_map(|node| match node {
            PlanNode::Task { node, share, .. } => {
                (node.state != TaskState::Dropped).then_some((node.weight.0.get(), *share))
            }
            PlanNode::Observed { share, counted, .. } => counted.then_some((1, *share)),
        });
        weighted(parts)
    }

    fn task_node<'a>(
        &'a self,
        key: &'a TaskKey,
        children: &BTreeMap<&'a TaskKey, Vec<&'a TaskKey>>,
    ) -> PlanNode<'a> {
        let node = &self.tasks[key];
        let kids: Vec<PlanNode<'a>> = children
            .get(key)
            .into_iter()
            .flatten()
            .map(|child| self.task_node(child, children))
            .collect();
        let counted = kids.iter().filter_map(|kid| match kid {
            PlanNode::Task { node, share, .. } => {
                (node.state != TaskState::Dropped).then_some((node.weight.0.get(), *share))
            }
            PlanNode::Observed { .. } => None,
        });
        let leaf = Share::new(if matches!(node.state, TaskState::Done { .. }) {
            1.0
        } else {
            0.0
        });
        PlanNode::Task {
            key,
            node,
            share: weighted(counted).unwrap_or(leaf),
            children: kids,
        }
    }

    /// The parent to draw `key` under, or `None` if it has none, its parent is unknown, or
    /// its ancestors loop (a parent cycle made of assignments, each valid on its own).
    fn effective_parent(&self, key: &TaskKey) -> Option<&TaskKey> {
        let parent = self.tasks.get(key)?.parent.as_ref()?;
        let mut seen = BTreeSet::from([key]);
        let mut at = parent;
        loop {
            if !seen.insert(at) {
                return None;
            }
            match self.tasks.get(at)?.parent.as_ref() {
                Some(next) => at = next,
                None => return self.tasks.contains_key(parent).then_some(parent),
            }
        }
    }

    /// One precedence rule: a human plan is the skeleton, and an agent's self-reported
    /// tasks replace its observed plan. Otherwise the observed plan counts.
    fn counts_observed(&self, run: &RunId, plan: &ObservedPlan) -> bool {
        let reported = |by: PlanAuthor| self.tasks.values().any(|t| t.by == by);
        plan.share().is_some() && !reported(PlanAuthor::Human) && !reported(PlanAuthor::Agent(*run))
    }

    fn set_task(&mut self, at: UnixMillis, by: PlanAuthor, key: TaskKey, patch: &TaskPatch) {
        let node = self.tasks.entry(key).or_insert_with(|| TaskNode {
            parent: None,
            title: String::new(),
            weight: Weight(NonZeroU32::MIN),
            state: TaskState::Pending,
            by,
            updated_at: at,
        });
        if let Some(parent) = &patch.parent {
            node.parent = *parent;
        }
        if let Some(title) = &patch.title {
            node.title = title.clone();
        }
        if let Some(weight) = patch.weight {
            node.weight = weight;
        }
        if let Some(state) = &patch.state {
            node.state = state.clone();
        }
        node.by = by;
        node.updated_at = at;
    }

    fn authored(&mut self, at: UnixMillis, author: &Author, event: &Event) -> bool {
        match event {
            Event::TaskSet { task, patch } => {
                let by = match author {
                    Author::Agent(run) => PlanAuthor::Agent(*run),
                    // `Event::check` admits only the human and agents.
                    _ => PlanAuthor::Human,
                };
                self.set_task(at, by, *task, patch);
                true
            }
            Event::RunRequested {
                run,
                purpose: RunPurpose::Agent(_),
            } => {
                self.agents.insert(*run);
                false
            }
            Event::RunStarted { run, .. } if self.agents.contains(run) => {
                self.prompts.remove(run);
                self.activity.insert(*run, Activity::Starting { since: at });
                true
            }
            Event::RunFinished { run, outcome, .. } if self.agents.contains(run) => {
                let ok = matches!(outcome, RunOutcome::Exited { code: 0 });
                self.prompts.remove(run);
                self.activity.insert(*run, Activity::Exited { at, ok });
                true
            }
            _ => false,
        }
    }

    fn observed(&mut self, fact: &Fact<'_>, run: RunId, event: &AgentEvent) -> bool {
        let (at, what) = (fact.at, &event.what);
        if let AgentWhat::Plan(op) = what {
            let plan = self.observed.entry(run).or_default();
            match op {
                PlanOp::Replace(items) => {
                    plan.items = items
                        .iter()
                        .enumerate()
                        .map(|(i, item)| (format!("{i:05}"), (item.content.clone(), item.status)))
                        .collect();
                }
                PlanOp::Upsert {
                    task,
                    subject,
                    status,
                } => {
                    let entry = plan
                        .items
                        .entry(task.clone())
                        .or_insert_with(|| (String::new(), PlanStatus::Pending));
                    if let Some(subject) = subject {
                        entry.0 = subject.clone();
                    }
                    if let Some(status) = status {
                        entry.1 = *status;
                    }
                }
            }
            plan.changed_at = Some(at);
            self.calls_since_plan_change.insert(run, 0);
            return true;
        }
        if let AgentWhat::ToolCall { .. } = what {
            *self.calls_since_plan_change.entry(run).or_default() += 1;
        }
        if !self.agents.contains(&run)
            || matches!(self.activity.get(&run), Some(Activity::Exited { .. }))
        {
            return matches!(what, AgentWhat::ToolCall { .. });
        }
        let prompts = self.prompts.entry(run).or_default();
        prompts.observe(at, event.sidechain, what);
        let waiting = prompts.activity();
        let next = match what {
            AgentWhat::ToolCall { name, .. } => Activity::Tool {
                name: name.clone(),
                since: at,
                call: fact.id.clone(),
            },
            AgentWhat::Prompt { .. }
            | AgentWhat::Thinking { .. }
            | AgentWhat::ToolResult { .. } => Activity::Thinking { since: at },
            AgentWhat::Reply { .. } | AgentWhat::Result { .. } => Activity::Writing { since: at },
            AgentWhat::TurnEnded { .. } => Activity::AwaitingHuman {
                since: at,
                why: WaitReason::TurnEnded,
            },
            AgentWhat::Interrupted if event.sidechain => return false,
            AgentWhat::Interrupted => Activity::AwaitingHuman {
                since: at,
                why: WaitReason::Interrupted,
            },
            AgentWhat::PermissionWait { .. } => match &waiting {
                Some(waiting) => waiting.clone(),
                None => return false,
            },
            AgentWhat::Usage { .. } | AgentWhat::Other { .. } | AgentWhat::Plan(_) => {
                return false;
            }
        };
        // Whatever else the agent does meanwhile, it needs the human first.
        self.activity.insert(run, waiting.unwrap_or(next));
        true
    }
    pub fn activities(&self) -> impl Iterator<Item = (&RunId, &Activity)> {
        self.activity.iter()
    }
    /// The permission prompt `run` waits at: when it appeared, which names it so an
    /// answer can say which one it is for, and the call it asks about
    /// (`WaitReason::Permission`). `None` when it waits at none.
    pub fn permission(&self, run: &RunId) -> Option<(UnixMillis, Option<&AskedCall>)> {
        match self.activity.get(run)? {
            Activity::AwaitingHuman {
                since,
                why: WaitReason::Permission { asked, .. },
            } => Some((*since, asked.as_ref())),
            _ => None,
        }
    }
    pub fn staleness(&self) -> impl Iterator<Item = (&RunId, u32)> {
        self.calls_since_plan_change.iter().map(|(r, n)| (r, *n))
    }
}

impl Projection for Progress {
    const NAME: &'static str = "progress";
    const VERSION: u32 = 2;
    const READS: &'static [SourceFamily] = &[SourceFamily::AgentSession, SourceFamily::AgentHook];
    fn apply(&mut self, fact: &Fact<'_>) -> bool {
        match &fact.body {
            FactBody::Authored { author, event } => self.authored(fact.at, author, event),
            FactBody::Observed {
                source,
                obs: Observation::Agent(event),
                ..
            } => self.observed(fact, source.run, event),
            FactBody::Observed { .. } => false,
        }
    }
}

impl ObservedPlan {
    /// Completed over live (not deleted) items; `None` with no live items.
    pub fn share(&self) -> Option<Share> {
        let live = self
            .items
            .values()
            .filter(|(_, s)| *s != PlanStatus::Deleted);
        let parts = live.map(|(_, s)| {
            (
                1,
                Share::new(f64::from(u8::from(*s == PlanStatus::Completed))),
            )
        });
        weighted(parts)
    }
}

/// Weighted mean of shares; `None` when there is nothing to weigh.
fn weighted(parts: impl Iterator<Item = (u32, Share)>) -> Option<Share> {
    let (mut sum, mut total) = (0.0, 0u64);
    for (weight, share) in parts {
        sum += f64::from(weight) * share.get();
        total += u64::from(weight);
    }
    (total > 0).then(|| Share::new(sum / total as f64))
}
