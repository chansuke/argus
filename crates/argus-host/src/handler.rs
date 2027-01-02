//! The only `argus_api::Handler`: maps view models to core events (validation at the
//! boundary: strings -> ids, paths, trees; wire enums -> core enums) and core views to
//! view models. Business rules stay in the core; this is translation plus routing to
//! ledger threads.

use argus_api::vm::*;
use argus_api::{ApiError, Caller, Handler};
use std::path::PathBuf;

use argus_core::diff::HeadDiff;
use argus_core::event::{self, CheckRequest, CheckSpec, DevicePlatform, LeanMode, TlaEngine};
use argus_core::event::{
    AgentLaunch, Anchor, Author, Decision, Event, JobInfo, JobOrigin, Rejected, ReviewLens,
    ReviewSpec, RunPurpose, TaskPatch, TaskState, Weight,
};
use argus_core::ids::{
    BookmarkId, CommentId, CommitOid, DecisionId, FactId, FindingId, GitOid, Id128, InputId, JobId,
    LedgerRef, LineRange, ModelId, RepoPath, RunId, SkillName, SourceId, TaskKey, ThreadId,
    TreeOid, UnixMillis,
};
use argus_core::ledger::Reading;
use argus_core::ledger::{JobLedger, LedgerError, Submitted};
use argus_core::models::AgentCli;
use argus_core::models::{self, ModelChoice, ModelSet, PresetName, ReviewerChoice, UnknownPreset};
use argus_core::period::Period;
use argus_core::period::{BucketWidth, Window};
use argus_core::source::{
    AgentWhat, Observation, PlanStatus, SourceKind, SourceMeta, SourceOrigin,
};
use argus_core::views::packet::{self, PacketConfig};
use argus_core::views::{
    GateState, MetaViews, checks, conversation, glance, insights, progress, review, stats, timeline,
};
use argus_json::Json;
use argus_log::{EventId, Seq};

use crate::ledger_thread::{LedgerHandle, LoopViews};
use crate::pulse::Dep;
use crate::{HostInner, clock, git};

pub(crate) struct ApiHandler<'h> {
    host: &'h HostInner,
    /// What this evaluation read (`LedgerHandle::read` appends). `Host::subscribe` keeps
    /// it as the subscription's dependencies; one-shot calls drop it.
    pub(crate) deps: Vec<Dep>,
}

impl<'h> ApiHandler<'h> {
    pub(crate) fn new(host: &'h HostInner) -> Self {
        Self {
            host,
            deps: Vec::new(),
        }
    }
}

/// `Caller` -> `Author`. Desktop, CLI, and paired phones are `Human`; agents are bound to
/// their own run and cannot speak as anyone else.
fn author(caller: &Caller) -> Result<argus_core::event::Author, ApiError> {
    match caller {
        Caller::Local | Caller::Phone { .. } => Ok(Author::Human),
        Caller::Agent { run } => Ok(Author::Agent(RunId(id(run, "caller.run")?))),
    }
}

fn id(text: &str, path: &str) -> Result<Id128, ApiError> {
    Id128::parse(text).ok_or_else(|| ApiError::BadInput {
        path: path.into(),
        what: format!("not an id: {text:?}"),
    })
}

/// A request id becomes the id of what it creates, so a retried request creates nothing new.
fn derived(namespace: &str, request_id: &str) -> Id128 {
    Id128::derive(namespace, request_id.as_bytes())
}

fn tree(text: &str, path: &str) -> Result<GitOid, ApiError> {
    GitOid::parse(text).ok_or_else(|| ApiError::BadInput {
        path: path.into(),
        what: format!("not a git object id: {text:?}"),
    })
}

fn finding(text: &str) -> Result<FindingId, ApiError> {
    FindingId::parse(text).ok_or_else(|| ApiError::BadInput {
        path: "finding".into(),
        what: format!("not a finding id: {text:?}"),
    })
}

fn anchor(input: AnchorInput) -> Result<Anchor, ApiError> {
    let bad = |path: &str, what: String| ApiError::BadInput {
        path: format!("anchor.{path}"),
        what,
    };
    Ok(match input {
        AnchorInput::Code {
            tree: t,
            path,
            start,
            end,
        } => Anchor::Code {
            tree: tree(&t, "anchor.tree")?,
            path: RepoPath::parse(&path)
                .ok_or_else(|| bad("path", format!("not a path in the repository: {path:?}")))?,
            lines: LineRange::new(start, end)
                .ok_or_else(|| bad("start", format!("not a line range: {start}-{end}")))?,
        },
        AnchorInput::Task { task } => Anchor::Task(TaskKey(id(&task, "anchor.task")?)),
        AnchorInput::Fact { fact } => Anchor::Fact(
            FactId::parse(&fact).ok_or_else(|| bad("fact", format!("not a fact id: {fact:?}")))?,
        ),
        AnchorInput::Window { start_ms, width } => Anchor::Window(Window {
            width: bucket_width(width),
            start: UnixMillis(start_ms),
        }),
    })
}

const RAW_PAGE_MAX: u16 = 500;
const CONVERSATION_PAGE_MAX: u16 = 200;
/// Characters of one text a conversation entry carries; the raw log has the rest.
const CLIP_CHARS: usize = 20_000;
const REVIEW_TRIES: usize = 3;

/// `None` when `diff` is not of the current head (it moved): read again.
fn review_screen(
    l: &JobLedger,
    job: String,
    diff: Option<&HeadDiff>,
    cfg: &PacketConfig,
    now: UnixMillis,
) -> Option<ReviewScreen> {
    let views = l.views();
    let review = views.review();
    let head_tree = review.head().map(|h| h.snapshot.tree.clone());
    let mut screen = ReviewScreen {
        job,
        state: job_state(views.glance(now).state),
        base: views
            .runs()
            .job()
            .map(|j| j.base.as_str().to_owned())
            .unwrap_or_default(),
        head: None,
        headline: None,
        agenda: Vec::new(),
        unattached: Vec::new(),
        threads: Vec::new(),
        reviews: review
            .reviews()
            .map(|(run, r)| review_card(run, r))
            .collect(),
        checks: views
            .checks()
            .latest_runs()
            .map(|(run, c)| check_card(run, c, head_tree.as_ref()))
            .collect(),
        window: Vec::new(),
        drafts: review.feedback(None).len() as u32,
        can_merge: false,
    };
    let Some(diff) = diff else {
        // No head yet; one that arrived since the first read needs its diff.
        return head_tree.is_none().then_some(screen);
    };
    let packet = views.review_packet(diff, cfg).ok()?;
    screen.head = Some(HeadRef {
        tree: packet.head.snapshot.tree.as_str().to_owned(),
        seq: review.snapshots().len() as u32,
    });
    screen.headline = Some(headline(&packet));
    screen.agenda = packet.agenda.iter().map(agenda_item).collect();
    screen.unattached = packet.unattached.iter().map(finding_view).collect();
    screen.threads = packet.loose_threads.iter().map(thread_view).collect();
    screen.window = packet.window.iter().map(|e| e.fact.to_string()).collect();
    screen.can_merge = packet.approved.is_some();
    Some(screen)
}

fn headline(p: &packet::ReviewPacket<'_>) -> Headline {
    let h = &p.headline;
    Headline {
        round: p.round,
        files: h.files,
        added: h.added,
        removed: h.removed,
        checks: gate(h.checks),
        ai: h
            .ai
            .iter()
            .map(|t| AiTally {
                model: model_pick(&t.model),
                high: t.by_severity[0],
                medium: t.by_severity[1],
                low: t.by_severity[2],
                nit: t.by_severity[3],
                unstructured: t.unstructured,
            })
            .collect(),
        pending_reviews: h.pending_reviews,
        unaddressed: h.unaddressed,
        unexplained: h.unexplained,
        withheld: p
            .head
            .snapshot
            .withheld
            .iter()
            .map(|p| p.as_str().to_owned())
            .collect(),
    }
}

fn model_pick(m: &ModelChoice) -> ModelPick {
    ModelPick {
        agent: agent_wire(m.cli),
        model: m.model.0.clone(),
        effort: m.effort.map(|e| match e {
            models::Effort::Low => Effort::Low,
            models::Effort::Medium => Effort::Medium,
            models::Effort::High => Effort::High,
            models::Effort::Max => Effort::Max,
        }),
    }
}

fn severity(s: argus_core::source::Severity) -> Severity {
    match s {
        argus_core::source::Severity::High => Severity::High,
        argus_core::source::Severity::Medium => Severity::Medium,
        argus_core::source::Severity::Low => Severity::Low,
        argus_core::source::Severity::Nit => Severity::Nit,
    }
}

fn lines(path: &RepoPath, at: LineRange) -> Lines {
    Lines {
        path: path.as_str().to_owned(),
        start: at.start(),
        end: at.end(),
    }
}

fn applicability(a: &packet::Applicability) -> Applicability {
    match a {
        packet::Applicability::Current => Applicability::Current {},
        packet::Applicability::CarriedForward { from } => Applicability::CarriedForward {
            from_tree: from.as_str().to_owned(),
        },
    }
}

fn facts(f: &[FactId]) -> Vec<String> {
    f.iter().map(|f| f.to_string()).collect()
}

fn agenda_item(a: &packet::AgendaItem<'_>) -> AgendaItem {
    let h = a.hunk;
    AgendaItem {
        hunk: HunkView {
            path: h.anchor.path.as_str().to_owned(),
            old_start: h.header.old_start,
            old_len: h.header.old_len,
            new_start: h.header.new_start,
            new_len: h.header.new_len,
            text: h.text.clone(),
        },
        tier: match a.tier {
            packet::Tier::Blocking => Tier::Blocking,
            packet::Tier::Suspicious => Tier::Suspicious,
            packet::Tier::Normal => Tier::Normal,
            packet::Tier::Collapsed => Tier::Collapsed,
        },
        signals: a
            .signals
            .iter()
            .map(|s| match s {
                packet::Signal::CheckFailed { run } => Signal::CheckFailed {
                    run: run.0.to_string(),
                },
                packet::Signal::Finding {
                    severity: s,
                    agreeing_models,
                } => Signal::Finding {
                    severity: severity(*s),
                    agreeing_models: *agreeing_models,
                },
                packet::Signal::Unaddressed(t) => Signal::Unaddressed {
                    thread: t.0.to_string(),
                },
                packet::Signal::Unexplained => Signal::Unexplained {},
                packet::Signal::SensitivePath => Signal::SensitivePath {},
            })
            .collect(),
        provenance: match &a.provenance {
            packet::Provenance::Direct {
                facts: f,
                coverage_permille,
            } => Provenance::Direct {
                facts: facts(f),
                coverage_permille: *coverage_permille,
            },
            packet::Provenance::ViaShell { facts: f } => Provenance::ViaShell { facts: facts(f) },
            packet::Provenance::Unexplained => Provenance::Unexplained {},
        },
        findings: a.findings.iter().map(finding_view).collect(),
        threads: a.threads.iter().map(thread_view).collect(),
    }
}

fn finding_view(f: &packet::FindingRef<'_>) -> FindingView {
    let at = match &f.finding.anchor {
        Some(Anchor::Code {
            path, lines: at, ..
        }) => Some(lines(path, *at)),
        _ => None,
    };
    FindingView {
        id: f.finding.id.to_string(),
        run: f.run.0.to_string(),
        model: model_pick(f.model),
        severity: severity(f.finding.severity),
        title: f.finding.title.clone(),
        body: f.finding.body.clone(),
        at,
        applicability: applicability(&f.applicability),
        agreeing_models: f.agreeing_models,
        dismissed: f.dismissed,
        promoted: f.promoted,
    }
}

fn thread_view(t: &packet::ThreadRef<'_>) -> ThreadView {
    let code_path = match &t.thread.anchor {
        Anchor::Code { path, .. } => Some(path),
        _ => None,
    };
    ThreadView {
        id: t.id.0.to_string(),
        at: code_path.zip(t.at).map(|(path, at)| lines(path, at)),
        // A code thread whose lines no longer exist at head.
        outdated: code_path.is_some() && t.at.is_none(),
        resolved: t.thread.resolved,
        unaddressed: t.unaddressed,
        from_finding: match &t.thread.origin {
            review::ThreadOrigin::Human => None,
            review::ThreadOrigin::Promoted(f) => Some(f.to_string()),
        },
        comments: t
            .thread
            .comments
            .iter()
            .map(|c| Comment {
                id: c.id.0.to_string(),
                at_ms: c.at.0,
                body: c.body.clone(),
                draft: c.sent_by.is_none(),
            })
            .collect(),
    }
}

fn review_card(run: &RunId, r: &review::ReviewRun) -> ReviewRunCard {
    ReviewRunCard {
        run: run.0.to_string(),
        model: model_pick(&r.spec.llm.model),
        lens: match r.spec.lens {
            ReviewLens::General => Lens::General,
            ReviewLens::Correctness => Lens::Correctness,
            ReviewLens::Security => Lens::Security,
            ReviewLens::Tests => Lens::Tests,
        },
        tree: r.spec.tree.as_str().to_owned(),
        state: match &r.output {
            review::ReviewOutput::Running => ReviewRunState::Running {},
            review::ReviewOutput::Findings(f) => ReviewRunState::Findings {
                count: f.len() as u32,
            },
            review::ReviewOutput::Unstructured { text, .. } => {
                ReviewRunState::Unstructured { text: text.clone() }
            }
            review::ReviewOutput::Failed { reason } => ReviewRunState::Failed {
                reason: reason.clone(),
            },
        },
        raw_source: r.sources.first().map(|s| s.0.to_string()),
    }
}

fn platform(p: DevicePlatform) -> Platform {
    match p {
        DevicePlatform::Ios => Platform::Ios,
        DevicePlatform::Android => Platform::Android,
    }
}

fn check_card(run: &RunId, c: &checks::CheckRun, head: Option<&TreeOid>) -> CheckCard {
    let tree = &c.request.tree;
    CheckCard {
        run: run.0.to_string(),
        target: match c.request.spec.target() {
            argus_core::event::CheckTarget::Tla { spec, config } => CheckTarget::Tla {
                spec: spec.as_str().to_owned(),
                config: config.map(|c| c.as_str().to_owned()),
            },
            argus_core::event::CheckTarget::Lean { root } => CheckTarget::Lean {
                root: root.as_str().to_owned(),
            },
            argus_core::event::CheckTarget::Device {
                project,
                platform: p,
            } => CheckTarget::Device {
                project: project.as_str().to_owned(),
                platform: platform(p),
            },
        },
        engine: match &c.request.spec {
            CheckSpec::Tla { engine, .. } => Some(match engine {
                TlaEngine::JavaTlc => Engine::JavaTlc,
                TlaEngine::Tlars => Engine::Tlars,
            }),
            _ => None,
        },
        tree: tree.as_str().to_owned(),
        applicability: if head == Some(tree) {
            Applicability::Current {}
        } else {
            Applicability::CarriedForward {
                from_tree: tree.as_str().to_owned(),
            }
        },
        verdict: c.verdict.as_ref().map(|(_, v)| match v {
            argus_core::source::CheckVerdict::Proved => CheckVerdict::Proved {},
            argus_core::source::CheckVerdict::Holes { sorries } => {
                CheckVerdict::Holes { sorries: *sorries }
            }
            argus_core::source::CheckVerdict::Refuted { summary, trace } => CheckVerdict::Refuted {
                summary: summary.clone(),
                trace: facts(trace),
            },
            argus_core::source::CheckVerdict::Passed => CheckVerdict::Passed {},
            argus_core::source::CheckVerdict::ToolError { summary } => CheckVerdict::ToolError {
                summary: summary.clone(),
            },
            argus_core::source::CheckVerdict::Cancelled => CheckVerdict::Cancelled {},
        }),
        evidence: c
            .evidence
            .iter()
            .map(|a| Evidence {
                run: run.0.to_string(),
                name: a.name.clone(),
                media_type: a.media_type.clone(),
                blob: a.blob.hex(),
                len: a.len.to_string(),
            })
            .collect(),
        // Device previews are served once device checks run.
        preview_url: None,
    }
}

/// The source a frame belongs to, when its actor is a source (`src-<id>`).
fn source_of(event: &EventId) -> Option<SourceId> {
    let id = event.actor.as_str().strip_prefix("src-")?;
    Id128::parse(id).map(SourceId)
}

fn fact_of(event: EventId) -> FactId {
    FactId { event, part: 0 }
}

fn not_found(e: LedgerError) -> ApiError {
    match e {
        LedgerError::UnknownSource(s) => ApiError::NotFound {
            what: format!("source {}", s.0),
        },
        LedgerError::Log(argus_log::LogError::NotFound { .. }) => ApiError::NotFound {
            what: "no such frame".into(),
        },
        other => ledger_error(other),
    }
}

fn raw_format(kind: SourceKind) -> RawFormat {
    match kind {
        SourceKind::Terminal => RawFormat::Terminal,
        SourceKind::TlcTool | SourceKind::LeanText | SourceKind::PlainText => RawFormat::Text,
        SourceKind::ClaudeTranscript
        | SourceKind::ClaudeStreamJson
        | SourceKind::ClaudeHook
        | SourceKind::CodexRollout
        | SourceKind::CodexExec
        | SourceKind::CodexAgentExec
        | SourceKind::LeanJson
        | SourceKind::EasEvents => RawFormat::Json,
    }
}

/// Exact bytes, and argus's reading beside them: an authored event is its stored JSON;
/// an observed frame lists what argus decoded from it (display only).
fn raw_record(r: argus_core::ledger::RawRecord) -> RawRecord {
    let (text, is_utf8) = match String::from_utf8(r.bytes) {
        Ok(t) => (t, true),
        Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), false),
    };
    let (source, format, repeat, reading) = match &r.reading {
        Reading::Authored { .. } => {
            let reading = argus_json::parse(text.as_bytes()).unwrap_or_else(|_| Json::str(&text));
            (None, RawFormat::Event, false, reading)
        }
        Reading::Observed {
            source,
            decoded,
            repeat,
        } => {
            let observations = decoded
                .iter()
                .map(|o| Json::str(format!("{o:?}")))
                .collect();
            let reading = Json::Obj(vec![
                ("kind".into(), Json::str(format!("{:?}", source.kind))),
                ("observations".into(), Json::Arr(observations)),
            ]);
            (
                Some(source.id.0.to_string()),
                raw_format(source.kind),
                *repeat,
                reading,
            )
        }
    };
    RawRecord {
        fact: fact_of(r.id).to_string(),
        source,
        format,
        stamp: format!("{}.{}", r.stamp.wall_ns, r.stamp.logical),
        text,
        is_utf8,
        repeat,
        reading,
    }
}

fn clip(text: &str) -> Clip {
    match text.char_indices().nth(CLIP_CHARS) {
        Some((cut, _)) => Clip {
            text: text[..cut].to_owned(),
            more: u32::try_from(text[cut..].chars().count()).unwrap_or(u32::MAX),
        },
        None => Clip {
            text: text.to_owned(),
            more: 0,
        },
    }
}

/// `<at_ms>/<fact>`: where an entry sorts, so a page can start before it.
fn conversation_cursor(at: UnixMillis, fact: &FactId) -> String {
    format!("{}/{fact}", at.0)
}

fn parse_conversation_cursor(field: &str, s: &str) -> Result<(UnixMillis, FactId), ApiError> {
    let bad = || ApiError::BadInput {
        path: field.into(),
        what: format!("not an entry cursor: {s:?}"),
    };
    let (at, fact) = s.split_once('/').ok_or_else(bad)?;
    let at = at.parse().map_err(|_| bad())?;
    Ok((UnixMillis(at), FactId::parse(fact).ok_or_else(bad)?))
}

type Frames = std::collections::BTreeMap<EventId, Result<argus_core::ledger::RawRecord, String>>;

/// What one fact says, read back from its stored frame.
enum Stored<'a> {
    Agent(&'a argus_core::source::AgentEvent),
    Typed(&'a [u8]),
}

fn stored<'a>(frames: &'a Frames, fact: &FactId) -> Result<Stored<'a>, String> {
    let record = frames
        .get(&fact.event)
        .ok_or_else(|| "not read".to_owned())?
        .as_ref()
        .map_err(Clone::clone)?;
    match &record.reading {
        Reading::Observed { decoded, .. } => match decoded.iter().nth(usize::from(fact.part)) {
            Some(Observation::Agent(event)) => Ok(Stored::Agent(event)),
            _ => Err("the stored record no longer reads as this entry".into()),
        },
        Reading::Authored {
            event: Event::RunInput { bytes, .. },
            ..
        } => Ok(Stored::Typed(bytes)),
        Reading::Authored { .. } => Err("not an input".into()),
    }
}

/// A result's output as stored. `at` is when the view saw it written.
fn tool_output(frames: &Frames, fact: &FactId, at: UnixMillis) -> Result<ToolOutput, String> {
    let Stored::Agent(event) = stored(frames, fact)? else {
        return Err("an input where a tool result was".into());
    };
    let AgentWhat::ToolResult {
        is_error, output, ..
    } = &event.what
    else {
        return Err("the stored record no longer reads as a tool result".into());
    };
    Ok(ToolOutput {
        fact: fact.to_string(),
        at_ms: at.0,
        ok: !is_error,
        output: clip(output),
    })
}

fn call_state(frames: &Frames, end: &conversation::CallEnd) -> CallState {
    use conversation::CallEnd as E;
    match end {
        E::Open => CallState::Running {},
        E::RunEnded { at } => CallState::NoResult { at_ms: at.0 },
        E::Result { at, fact } => match tool_output(frames, fact, *at) {
            Ok(output) => CallState::Done { output },
            Err(what) => CallState::Unreadable {
                fact: fact.to_string(),
                what,
            },
        },
    }
}

/// An entry in the agent's own words. Every `AgentWhat` is named, so one the view starts
/// showing cannot fall through to `Unreadable` unnoticed.
fn said(frames: &Frames, at: UnixMillis, fact: &FactId, entry: &conversation::Entry) -> Said {
    use conversation::EntryKind as K;
    let event = match stored(frames, fact) {
        Ok(Stored::Agent(event)) => event,
        Ok(Stored::Typed(bytes)) => {
            let K::Typed { by } = entry.kind else {
                return Said::Unreadable {
                    what: "input stored where the conversation has none".into(),
                };
            };
            let text = String::from_utf8_lossy(bytes);
            return Said::Typed {
                by: typist(by),
                text: clip(&text),
                utf8: std::str::from_utf8(bytes).is_ok(),
            };
        }
        Err(what) => return Said::Unreadable { what },
    };
    let mismatch = || Said::Unreadable {
        what: format!(
            "the stored record reads as {:?}, not as {:?}",
            event.what, entry.kind
        ),
    };
    if !same_kind(&event.what, &entry.kind) {
        return mismatch();
    }
    match &event.what {
        AgentWhat::Prompt { text } => Said::Prompt { text: clip(text) },
        AgentWhat::Reply { text, model } => Said::Reply {
            text: clip(text),
            model: model.as_ref().map(|m| m.0.clone()),
        },
        AgentWhat::Thinking { text } => Said::Thinking { text: clip(text) },
        AgentWhat::ToolCall {
            call,
            name,
            input_json,
            ..
        } => {
            let K::ToolCall { end } = &entry.kind else {
                return mismatch();
            };
            Said::ToolCall {
                call: call.0.clone(),
                name: name.0.clone(),
                input: clip(input_json),
                state: call_state(frames, end),
            }
        }
        AgentWhat::ToolResult { call, .. } => match tool_output(frames, fact, at) {
            Ok(output) => Said::ToolResult {
                call: call.0.clone(),
                output,
            },
            Err(what) => Said::Unreadable { what },
        },
        AgentWhat::PermissionWait { asked } => Said::Permission {
            tool: asked.as_ref().map(|a| a.name.0.clone()),
            input: asked.as_ref().map(|a| clip(&a.input_json)),
        },
        AgentWhat::Interrupted => Said::Interrupted {},
        AgentWhat::TurnEnded { stop_reason } => Said::TurnEnded {
            stop_reason: stop_reason.clone(),
        },
        AgentWhat::Result { text, is_error } => Said::Result {
            text: clip(text),
            ok: !is_error,
        },
        // The view keeps none of these, so a stored record that reads as one has changed.
        AgentWhat::Usage { .. } | AgentWhat::Plan(_) | AgentWhat::Other { .. } => mismatch(),
    }
}

/// Whether a stored record still reads as the entry the view made of it. Both sides are
/// named in full, so a new kind on either side must be placed here.
fn same_kind(what: &AgentWhat, kind: &conversation::EntryKind) -> bool {
    use conversation::EntryKind as K;
    match kind {
        K::Prompt => matches!(what, AgentWhat::Prompt { .. }),
        K::Reply => matches!(what, AgentWhat::Reply { .. }),
        K::Thinking => matches!(what, AgentWhat::Thinking { .. }),
        K::ToolCall { .. } => matches!(what, AgentWhat::ToolCall { .. }),
        K::ToolResult => matches!(what, AgentWhat::ToolResult { .. }),
        K::Permission { named } => {
            matches!(what, AgentWhat::PermissionWait { asked } if asked.is_some() == *named)
        }
        K::Interrupted => matches!(what, AgentWhat::Interrupted),
        K::TurnEnded => matches!(what, AgentWhat::TurnEnded { .. }),
        K::Result => matches!(what, AgentWhat::Result { .. }),
        K::Typed { .. } => false,
    }
}

fn typist(t: conversation::Typist) -> Typist {
    match t {
        conversation::Typist::Human => Typist::Human,
        conversation::Typist::Host => Typist::Host,
    }
}

fn frame_error(e: LedgerError) -> String {
    match e {
        LedgerError::Pruned(_) => "its log was removed to save space".into(),
        other => format!("{other:?}"),
    }
}

fn ledger_error(e: LedgerError) -> ApiError {
    match e {
        LedgerError::Rejected(Rejected::NotHead { head }) => ApiError::StaleHead {
            head: head.map(|h| h.as_str().to_owned()),
        },
        LedgerError::Rejected(r) => ApiError::Rejected {
            what: format!("{r:?}"),
        },
        other => ApiError::Internal {
            what: format!("{other:?}"),
        },
    }
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::Internal {
        what: e.to_string(),
    }
}

impl ApiHandler<'_> {
    fn job_handle(&self, job: &str) -> Result<(JobId, LedgerHandle), ApiError> {
        let job = JobId(id(job, "job")?);
        let handle = self.host.job(job).ok_or_else(|| ApiError::NotFound {
            what: format!("job {}", job.0),
        })?;
        Ok((job, handle))
    }

    fn meta_handle(&self) -> Result<LedgerHandle<MetaViews>, ApiError> {
        self.host.meta().ok_or_else(|| ApiError::Internal {
            what: "the meta ledger is not open".into(),
        })
    }

    /// The candidate and whether it can still be accepted by a write with id `by`: it is
    /// proposed, or `by` already accepted it (a retried request).
    fn candidate(
        &mut self,
        meta: &LedgerHandle<MetaViews>,
        text: &str,
        by: Option<RunId>,
    ) -> Result<(FindingId, argus_core::source::RawCandidate), ApiError> {
        let id = FindingId::parse(text).ok_or_else(|| ApiError::BadInput {
            path: "candidate".into(),
            what: format!("not a candidate id: {text:?}"),
        })?;
        let key = id.clone();
        let found = meta.read(&mut self.deps, move |l| {
            l.views().insights().get(&key).map(|c| {
                let open = match &c.status {
                    insights::CandidateStatus::Proposed => true,
                    insights::CandidateStatus::Accepted { run, .. } => Some(*run) == by,
                    _ => false,
                };
                (c.raw.clone(), open)
            })
        });
        match found {
            None => Err(ApiError::NotFound {
                what: format!("candidate {text}"),
            }),
            Some((_, false)) => Err(ApiError::Rejected {
                what: format!("candidate {text} was already dismissed or written"),
            }),
            Some((raw, true)) => Ok((id, raw)),
        }
    }

    fn submit<V: LoopViews>(
        &self,
        handle: &LedgerHandle<V>,
        author: Author,
        event: Event,
    ) -> Result<Ack, ApiError> {
        match handle.submit(author, event).map_err(ledger_error)? {
            Submitted::Appended(_) => Ok(Ack { duplicate: false }),
            Submitted::Duplicate(_) => Ok(Ack { duplicate: true }),
        }
    }
}

/// Skill names under each directory (`<dir>/<name>/`), sorted and without repeats. A
/// directory that cannot be read lists nothing.
fn existing_skills(dirs: &[PathBuf]) -> Vec<SkillName> {
    let mut names: Vec<SkillName> = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            entry.path().is_dir().then_some(())?;
            SkillName::parse(entry.file_name().to_str()?)
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The head snapshot's tree and base, for a run that looks at the head.
fn head(handle: &LedgerHandle, job: JobId, to: &str) -> Result<(TreeOid, CommitOid), ApiError> {
    let head = handle.read(&mut Vec::new(), |l| {
        l.views()
            .review()
            .head()
            .map(|h| (h.snapshot.tree.clone(), h.snapshot.base.clone()))
    });
    head.ok_or_else(|| ApiError::NotFound {
        what: format!("a snapshot of job {} to {to}", job.0),
    })
}

// Core -> wire for what the overview shows.
fn job_state(s: glance::JobState) -> JobState {
    match s {
        glance::JobState::Working => JobState::Working {},
        glance::JobState::AwaitingDecision => JobState::AwaitingDecision {},
        glance::JobState::ChangesRequested { delivered } => {
            JobState::ChangesRequested { delivered }
        }
        glance::JobState::Approved => JobState::Approved {},
        glance::JobState::Merging => JobState::Merging {},
        glance::JobState::Merged => JobState::Merged {},
        glance::JobState::Abandoned => JobState::Abandoned {},
    }
}
fn gate(g: GateState) -> Gate {
    match g {
        GateState::NotConfigured => Gate::NotConfigured {},
        GateState::Pending => Gate::Pending {},
        GateState::Green => Gate::Green {},
        GateState::Red { open } => Gate::Red { open },
        GateState::Stale => Gate::Stale {},
    }
}
fn activity(cli: AgentCli, a: &progress::Activity) -> Activity {
    use progress::{Activity as A, WaitReason};
    match a {
        A::Starting { since } => Activity::Starting { since_ms: since.0 },
        A::Thinking { since } => Activity::Thinking { since_ms: since.0 },
        A::Writing { since } => Activity::Writing { since_ms: since.0 },
        A::Tool { name, since, call } => Activity::Tool {
            name: name.0.clone(),
            since_ms: since.0,
            fact: call.to_string(),
        },
        A::AwaitingHuman { since, why } => Activity::AwaitingHuman {
            since_ms: since.0,
            wait: match why {
                WaitReason::Permission { asked, prompts } => Wait::Permission {
                    tool: asked.as_ref().map(|a| a.name.0.clone()),
                    input: asked.as_ref().map(|a| a.input_json.clone()),
                    prompts: *prompts,
                    can_allow: argus_core::plan::permission_input(
                        cli,
                        asked.as_ref().map(|a| &a.name),
                        argus_core::command::PermissionAnswer::Allow,
                    )
                    .is_some(),
                },
                WaitReason::TurnEnded => Wait::TurnEnded {},
                WaitReason::Interrupted => Wait::Interrupted {},
            },
        },
        A::Exited { at, ok } => Activity::Exited {
            at_ms: at.0,
            ok: *ok,
        },
    }
}
fn attention(a: &glance::Attention) -> Attention {
    use glance::Attention as A;
    match a {
        A::AwaitingPermission { since, run } => Attention::AwaitingPermission {
            since_ms: since.0,
            run: run.0.to_string(),
        },
        A::Counterexample { since } => Attention::Counterexample { since_ms: since.0 },
        A::ChecksFailing { since } => Attention::ChecksFailing { since_ms: since.0 },
        A::DeliveryFailed { since, decision } => Attention::DeliveryFailed {
            since_ms: since.0,
            decision: decision.0.to_string(),
        },
        A::AwaitingDecision { since } => Attention::AwaitingDecision { since_ms: since.0 },
        A::AgentWaiting { since, run } => Attention::AgentWaiting {
            since_ms: since.0,
            run: run.0.to_string(),
        },
        A::Stalled { since, run } => Attention::Stalled {
            since_ms: since.0,
            run: run.0.to_string(),
        },
        A::RunFailed { since, run } => Attention::RunFailed {
            since_ms: since.0,
            run: run.0.to_string(),
        },
    }
}

fn task_status(s: &TaskState) -> TaskStatus {
    match s {
        TaskState::Pending => TaskStatus::Pending {},
        TaskState::InProgress => TaskStatus::InProgress {},
        TaskState::Blocked { reason } => TaskStatus::Blocked {
            reason: reason.clone(),
        },
        TaskState::Done { result } => TaskStatus::Done {
            result: result.clone(),
        },
        TaskState::Dropped => TaskStatus::Dropped {},
    }
}

fn task_state(s: TaskStatus) -> TaskState {
    match s {
        TaskStatus::Pending {} => TaskState::Pending,
        TaskStatus::InProgress {} => TaskState::InProgress,
        TaskStatus::Blocked { reason } => TaskState::Blocked { reason },
        TaskStatus::Done { result } => TaskState::Done { result },
        TaskStatus::Dropped {} => TaskState::Dropped,
    }
}

fn plan_status(s: PlanStatus) -> TaskStatus {
    match s {
        PlanStatus::Pending => TaskStatus::Pending {},
        PlanStatus::InProgress => TaskStatus::InProgress {},
        PlanStatus::Completed => TaskStatus::Done { result: None },
        PlanStatus::Deleted => TaskStatus::Dropped {},
    }
}

/// Depth-first rows: a task, then its children one level deeper; an agent's own plan
/// is one row per item, its source the run.
fn plan_rows(node: &progress::PlanNode<'_>, depth: u16, out: &mut Vec<PlanRow>) {
    match node {
        progress::PlanNode::Task {
            key,
            node,
            share,
            children,
        } => {
            out.push(PlanRow {
                depth,
                key: Some(key.0.to_string()),
                title: node.title.clone(),
                status: task_status(&node.state),
                share: share.get(),
                source: match node.by {
                    progress::PlanAuthor::Human => "human".into(),
                    progress::PlanAuthor::Agent(run) => run.0.to_string(),
                },
                counted: node.state != TaskState::Dropped,
            });
            for child in children {
                plan_rows(child, depth + 1, out);
            }
        }
        progress::PlanNode::Observed {
            run, plan, counted, ..
        } => {
            for (title, status) in plan.items.values() {
                out.push(PlanRow {
                    depth,
                    key: None,
                    title: title.clone(),
                    status: plan_status(*status),
                    share: if *status == PlanStatus::Completed {
                        1.0
                    } else {
                        0.0
                    },
                    source: run.0.to_string(),
                    counted: *counted,
                });
            }
        }
    }
}

fn bucket_width(b: Bucket) -> BucketWidth {
    match b {
        Bucket::M15 => BucketWidth::M15,
        Bucket::H1 => BucketWidth::H1,
        Bucket::H4 => BucketWidth::H4,
    }
}

fn bucket_wire(w: BucketWidth) -> Bucket {
    match w {
        BucketWidth::M15 => Bucket::M15,
        BucketWidth::H1 => Bucket::H1,
        BucketWidth::H4 => Bucket::H4,
    }
}

fn timeline_item(at: UnixMillis, fact: &FactId, item: &timeline::Item) -> TimelineItem {
    use timeline::ItemKind as K;
    let lane = match item.lane {
        timeline::Lane::Agent(run) => Lane::Agent {
            run: run.0.to_string(),
        },
        timeline::Lane::Run(run) => Lane::Run {
            run: run.0.to_string(),
        },
        timeline::Lane::Human => Lane::Human {},
        timeline::Lane::Host => Lane::Host {},
    };
    let mut ok = None;
    let kind = match &item.kind {
        K::Prompt => ItemKind::Prompt,
        K::Reply => ItemKind::Reply,
        K::Thinking => ItemKind::Thinking,
        K::ToolCall { ok: done, .. } => {
            ok = *done;
            ItemKind::ToolCall
        }
        K::PlanChange => ItemKind::PlanChange,
        K::Snapshot => ItemKind::Snapshot,
        K::RunLifecycle => ItemKind::RunLifecycle,
        K::Finding => ItemKind::Finding,
        K::CheckVerdict => ItemKind::CheckVerdict,
        K::Artifact => ItemKind::Artifact,
        K::Comment => ItemKind::Comment,
        K::TaskChange => ItemKind::TaskChange,
        K::HumanInput => ItemKind::HumanInput,
        K::Decision => ItemKind::Decision,
        K::Discontinuity => ItemKind::Discontinuity,
        K::Unrecognized => ItemKind::Unrecognized,
    };
    TimelineItem {
        fact: fact.to_string(),
        lane,
        kind,
        title: item.title.clone(),
        at_ms: at.0,
        end_ms: item.ended_at.map(|t| t.0),
        ok,
    }
}

/// What one job contributes to the overview, read in one go on its loop.
struct JobSummary {
    glance: glance::Glance,
    card: JobCard,
}

fn summarize(ledger: &JobLedger, now: UnixMillis) -> Option<JobSummary> {
    let views = ledger.views();
    let info = views.runs().job()?.clone();
    let g = views.glance(now);
    let staleness: std::collections::BTreeMap<RunId, u32> =
        views.progress().staleness().map(|(r, n)| (*r, n)).collect();
    let agents = g
        .now
        .iter()
        .filter_map(|(run, a)| {
            let RunPurpose::Agent(launch) = &views.runs().get(run)?.purpose else {
                return None;
            };
            Some(AgentNow {
                run: run.0.to_string(),
                agent: agent_wire(launch.cli),
                model: launch.model.as_ref().map(|m| m.0.clone()),
                activity: activity(launch.cli, a),
                calls_since_plan_change: staleness.get(run).copied().unwrap_or(0),
            })
        })
        .collect();
    let updated = views
        .runs()
        .iter()
        .map(|(_, r)| r.requested_at.0)
        .max()
        .unwrap_or(0);
    let card = JobCard {
        job: info.job.0.to_string(),
        title: info.title.clone(),
        group: info.group.map(|g| g.to_string()),
        state: job_state(g.state),
        share: g.share.map(|s| s.get()),
        agents,
        review: gate(g.review),
        checks: gate(g.checks),
        open_leases: g.open_leases,
        attention: g.attention.iter().map(attention).collect(),
        updated_ms: updated,
    };
    Some(JobSummary { glance: g, card })
}

// Wire <-> core for closed sets. Exhaustive in both directions, so a variant added on
// either side fails to compile until mapped (the two lists cannot drift).
fn agent_cli(a: Agent) -> AgentCli {
    match a {
        Agent::Claude => AgentCli::Claude,
        Agent::Codex => AgentCli::Codex,
    }
}
/// A model named on the wire. The name becomes a command-line argument, so it may not
/// be empty, hold whitespace, or start like an option.
fn model_choice(pick: ModelPick) -> Result<ModelChoice, ApiError> {
    let name = pick.model;
    if name.is_empty() || name.starts_with('-') || name.chars().any(char::is_whitespace) {
        return Err(ApiError::BadInput {
            path: "model".into(),
            what: format!("not a model name: {name:?}"),
        });
    }
    Ok(ModelChoice {
        cli: agent_cli(pick.agent),
        model: ModelId(name),
        effort: pick.effort.map(|e| match e {
            Effort::Low => models::Effort::Low,
            Effort::Medium => models::Effort::Medium,
            Effort::High => models::Effort::High,
            Effort::Max => models::Effort::Max,
        }),
    })
}
fn agent_wire(a: AgentCli) -> Agent {
    match a {
        AgentCli::Claude => Agent::Claude,
        AgentCli::Codex => Agent::Codex,
    }
}
fn decision(v: Verdict) -> Decision {
    match v {
        Verdict::Approve => Decision::Approve,
        Verdict::RequestChanges => Decision::RequestChanges,
        Verdict::Abandon => Decision::Abandon,
    }
}
fn lens(l: Lens) -> ReviewLens {
    match l {
        Lens::General => ReviewLens::General,
        Lens::Correctness => ReviewLens::Correctness,
        Lens::Security => ReviewLens::Security,
        Lens::Tests => ReviewLens::Tests,
    }
}

impl Handler for ApiHandler<'_> {
    fn overview(&mut self, caller: &Caller, input: Empty) -> Result<Overview, ApiError> {
        self.deps.push(Dep::JobSet);
        let now = clock::now();
        let mut summaries = Vec::new();
        for job in self.host.job_ids() {
            let Some(handle) = self.host.job(job) else {
                continue;
            };
            if let Some(summary) = handle.read(&mut self.deps, move |l| summarize(l, now)) {
                summaries.push((job, summary));
            }
        }
        let titles: std::collections::BTreeMap<JobId, String> = summaries
            .iter()
            .map(|(j, s)| (*j, s.card.title.clone()))
            .collect();
        let queue = glance::queue(summaries.iter().map(|(j, s)| (*j, &s.glance)))
            .into_iter()
            .map(|(job, a)| QueueEntry {
                job: job.0.to_string(),
                title: titles[&job].clone(),
                attention: attention(a),
            })
            .collect();
        let jobs = summaries.into_iter().map(|(_, s)| s.card).collect();
        Ok(Overview { queue, jobs })
    }
    /// The job's card, plan, and head. `cursor` is the stamp of what was read, so it moves
    /// exactly when something shown here changed.
    fn job(&mut self, caller: &Caller, input: JobRef) -> Result<JobPulse, ApiError> {
        let (_, handle) = self.job_handle(&input.job)?;
        let now = clock::now();
        let mut deps = Vec::new();
        let detail = handle.read(&mut deps, move |l| {
            let summary = summarize(l, now)?;
            let views = l.views();
            let info = views.runs().job()?;
            let mut plan = Vec::new();
            for node in &views.progress().tree().roots {
                plan_rows(node, 0, &mut plan);
            }
            Some(JobDetail {
                card: summary.card,
                plan,
                worktree: info.worktree.display().to_string(),
                base: info.base.as_str().to_owned(),
                head: views.review().head().map(|h| HeadRef {
                    tree: h.snapshot.tree.as_str().to_owned(),
                    seq: views.review().snapshots().len() as u32,
                }),
            })
        });
        let cursor = deps.iter().map(|d| match d {
            Dep::Views { stamp, .. } => stamp.get().to_string(),
            _ => String::new(),
        });
        let cursor = cursor.collect::<Vec<_>>().join(".");
        self.deps.extend(deps);
        let detail = detail.ok_or_else(|| ApiError::NotFound {
            what: format!("job {}", input.job),
        })?;
        Ok(JobPulse { cursor, detail })
    }
    /// Items in `[from_ms, to_ms)`, and per-window counts when `bucket` is set.
    fn timeline(
        &mut self,
        caller: &Caller,
        input: TimelineQuery,
    ) -> Result<TimelinePage, ApiError> {
        let (_, handle) = self.job_handle(&input.job)?;
        let (from, to) = (UnixMillis(input.from_ms), UnixMillis(input.to_ms));
        let width = input.bucket.map(bucket_width);
        let page = handle.read(&mut self.deps, move |l| {
            let timeline = l.views().timeline();
            let items = timeline
                .range(from, to)
                .map(|(at, fact, item)| timeline_item(at, fact, item))
                .collect();
            let buckets = width
                .map(|w| timeline.buckets(w, from, to))
                .unwrap_or_default()
                .into_iter()
                .map(|b| {
                    let summary = b.summary.as_ref().and_then(|fact| {
                        // A summary arrives after its window closed.
                        timeline
                            .range(b.window.end(), UnixMillis(i64::MAX))
                            .find(|(_, f, _)| *f == fact)
                            .map(|(_, _, i)| i.title.clone())
                    });
                    TimelineBucket {
                        start_ms: b.window.start.0,
                        width: bucket_wire(b.window.width),
                        tool_calls: b.counts.values().map(|c| c.tool_calls).sum(),
                        tool_errors: b.counts.values().map(|c| c.tool_errors).sum(),
                        summary,
                    }
                })
                .collect();
            TimelinePage { items, buckets }
        });
        Ok(page)
    }
    /// Stored frames exactly as stored. With a source: a page of it in order, from
    /// `around_fact` (or its start); `next` is the fact to ask from for the page after.
    /// With only a fact: its source's page from there, or the one authored event.
    fn raw(&mut self, caller: &Caller, input: RawQuery) -> Result<RawPage, ApiError> {
        let (_, handle) = self.job_handle(&input.job)?;
        if input.limit == 0 || input.limit > RAW_PAGE_MAX {
            return Err(ApiError::BadInput {
                path: "limit".into(),
                what: format!("between 1 and {RAW_PAGE_MAX}"),
            });
        }
        let around = input
            .around_fact
            .as_deref()
            .map(|f| {
                FactId::parse(f).ok_or_else(|| ApiError::BadInput {
                    path: "around_fact".into(),
                    what: format!("not a fact id: {f:?}"),
                })
            })
            .transpose()?;
        let source = match (input.source.as_deref(), &around) {
            (Some(s), _) => Some(SourceId(id(s, "source")?)),
            (None, Some(fact)) => source_of(&fact.event),
            (None, None) => {
                return Err(ApiError::BadInput {
                    path: "source".into(),
                    what: "a source or a fact to start from".into(),
                });
            }
        };
        let limit = usize::from(input.limit);
        handle.read(&mut self.deps, move |l| match source {
            Some(source) => {
                let from = around
                    .filter(|f| source_of(&f.event) == Some(source))
                    .map_or(Seq::FIRST, |f| f.event.seq);
                let mut records = l.raw_page(source, from, limit + 1).map_err(not_found)?;
                let next = (records.len() > limit).then(|| {
                    let extra = records.pop().expect("more than limit");
                    fact_of(extra.id).to_string()
                });
                let records = records.into_iter().map(raw_record).collect();
                Ok(RawPage { records, next })
            }
            None => {
                let fact = around.expect("a fact when there is no source");
                let record = l.raw(&fact.event).map_err(not_found)?;
                Ok(RawPage {
                    records: vec![raw_record(record)],
                    next: None,
                })
            }
        })
    }
    /// The newest `limit` entries of the job's conversation before `before`. Each word is
    /// read from the stored frames, each log once (`Ledger::raw_many`).
    fn conversation(
        &mut self,
        caller: &Caller,
        input: ConversationQuery,
    ) -> Result<ConversationPage, ApiError> {
        let (_, handle) = self.job_handle(&input.job)?;
        if input.limit == 0 || input.limit > CONVERSATION_PAGE_MAX {
            return Err(ApiError::BadInput {
                path: "limit".into(),
                what: format!("between 1 and {CONVERSATION_PAGE_MAX}"),
            });
        }
        let point = |field: &str, c: Option<&str>| {
            c.map(|c| parse_conversation_cursor(field, c)).transpose()
        };
        let from = point("from", input.from.as_deref())?;
        let before = point("before", input.before.as_deref())?;
        let limit = usize::from(input.limit);
        let page = handle.read(&mut self.deps, move |l| {
            let view = l.views().conversation();
            let page = view.page(
                from.as_ref().map(|(at, f)| (*at, f)),
                before.as_ref().map(|(at, f)| (*at, f)),
                limit,
            );
            let mut wanted: Vec<EventId> = Vec::new();
            for (_, fact, entry) in &page.entries {
                wanted.push(fact.event.clone());
                if let conversation::EntryKind::ToolCall {
                    end: conversation::CallEnd::Result { fact, .. },
                } = &entry.kind
                {
                    wanted.push(fact.event.clone());
                }
            }
            wanted.sort();
            wanted.dedup();
            let read = l.raw_many(&wanted);
            let frames: Frames = wanted
                .into_iter()
                .zip(read)
                .map(|(id, r)| (id, r.map_err(frame_error)))
                .collect();
            let entries = page
                .entries
                .iter()
                .map(|(at, fact, entry)| ConversationEntry {
                    fact: fact.to_string(),
                    cursor: conversation_cursor(*at, fact),
                    run: entry.run.0.to_string(),
                    at_ms: at.0,
                    sidechain: entry.sidechain,
                    said: said(&frames, *at, fact, entry),
                })
                .collect();
            ConversationPage {
                entries,
                earlier: page.earlier,
                later: page.later,
                total: u32::try_from(view.len()).unwrap_or(u32::MAX),
            }
        });
        Ok(page)
    }
    /// The review packet as a screen. Two short reads with git between them, so the
    /// job's sequencer is never held while git runs; a snapshot landing in between
    /// (`HeadMoved`) starts over.
    fn review(&mut self, caller: &Caller, input: JobRef) -> Result<ReviewScreen, ApiError> {
        let (_, handle) = self.job_handle(&input.job)?;
        let now = clock::now();
        for _ in 0..REVIEW_TRIES {
            let (req, repo) = handle.read(&mut Vec::new(), |l| {
                let views = l.views();
                (
                    views.review().diff_request(),
                    views.runs().job().map(|j| j.repo.clone()),
                )
            });
            let diff = match (req, repo) {
                (Some(req), Some(repo)) => {
                    Some(self.host.diffs.get(&repo, &req).map_err(internal)?)
                }
                _ => None,
            };
            let cfg = self.host.config.packet.clone();
            let job = input.job.clone();
            let screen = handle.read(&mut self.deps, move |l| {
                review_screen(l, job, diff.as_deref(), &cfg, now)
            });
            if let Some(screen) = screen {
                return Ok(screen);
            }
        }
        Err(internal("the head kept moving while the review was read"))
    }
    fn presets(&mut self, caller: &Caller, input: Empty) -> Result<Presets, ApiError> {
        let presets = &self.host.config.presets;
        Ok(Presets {
            default: presets.default_name().as_str().to_owned(),
            presets: presets
                .iter()
                .map(|(name, models)| Preset {
                    name: name.as_str().to_owned(),
                    models: models.iter().map(model_pick).collect(),
                })
                .collect(),
        })
    }
    /// One review run per resolved model, all of the head snapshot. The models are
    /// resolved now and stored in the requests, so later preset edits change nothing here.
    fn request_review(
        &mut self,
        caller: &Caller,
        input: RequestReview,
    ) -> Result<RunRefs, ApiError> {
        let author = author(caller)?;
        let (job, handle) = self.job_handle(&input.job)?;
        let choice = match input.reviewers {
            Reviewers::Default {} => ReviewerChoice::Default,
            Reviewers::Preset { name } => {
                ReviewerChoice::Preset(PresetName::parse(&name).ok_or_else(|| {
                    ApiError::BadInput {
                        path: "reviewers.name".into(),
                        what: format!("not a preset name: {name:?}"),
                    }
                })?)
            }
            Reviewers::Models { models } => {
                let models = models
                    .into_iter()
                    .map(model_choice)
                    .collect::<Result<Vec<_>, _>>()?;
                ReviewerChoice::Models(ModelSet::new(models).ok_or_else(|| ApiError::BadInput {
                    path: "reviewers.models".into(),
                    what: "a review needs at least one model".into(),
                })?)
            }
        };
        let models = self
            .host
            .config
            .presets
            .resolve(&choice)
            .map_err(|UnknownPreset(name)| ApiError::BadInput {
                path: "reviewers.name".into(),
                what: format!("no preset named {:?}", name.as_str()),
            })?;
        let (tree, base) = head(&handle, job, "review")?;
        let panel = ReviewSpec::panel(
            derived("review", &input.request_id),
            &tree,
            &base,
            lens(input.lens),
            input.focus.as_deref(),
            &models,
        );
        let mut runs = Vec::new();
        for (run, purpose) in panel {
            self.submit(
                &handle,
                author.clone(),
                Event::RunRequested { run, purpose },
            )?;
            runs.push(RunRef {
                job: job.0.to_string(),
                run: run.0.to_string(),
            });
        }
        Ok(RunRefs { runs })
    }
    /// One check of the head snapshot; its run id derives from `request_id`. Device checks
    /// are refused until their idle cap and agent-driver prompt are designed.
    fn request_check(&mut self, caller: &Caller, input: RequestCheck) -> Result<RunRef, ApiError> {
        let author = author(caller)?;
        let (job, handle) = self.job_handle(&input.job)?;
        let path = |p: &str, at: &str| {
            RepoPath::parse(p).ok_or_else(|| ApiError::BadInput {
                path: format!("check.{at}"),
                what: format!("not a path in the repository: {p:?}"),
            })
        };
        let spec = match input.check {
            CheckChoice::Tla {
                spec,
                config,
                engine,
                workers,
            } => CheckSpec::Tla {
                spec: path(&spec, "spec")?,
                config: config.as_deref().map(|c| path(c, "config")).transpose()?,
                engine: match engine {
                    Engine::JavaTlc => TlaEngine::JavaTlc,
                    Engine::Tlars => TlaEngine::Tlars,
                },
                workers,
            },
            CheckChoice::Lean { root, files } => CheckSpec::Lean {
                root: path(&root, "root")?,
                mode: if files.is_empty() {
                    LeanMode::LakeBuild
                } else {
                    LeanMode::Files(
                        files
                            .iter()
                            .map(|f| path(f, "files"))
                            .collect::<Result<_, _>>()?,
                    )
                },
            },
            CheckChoice::Device { .. } => {
                return Err(ApiError::Rejected {
                    what: "device checks cannot be requested yet".into(),
                });
            }
        };
        let (tree, base) = head(&handle, job, "check")?;
        let run = RunId(derived("check", &input.request_id));
        let purpose = RunPurpose::Check(CheckRequest { tree, base, spec });
        self.submit(&handle, author, Event::RunRequested { run, purpose })?;
        Ok(RunRef {
            job: job.0.to_string(),
            run: run.0.to_string(),
        })
    }
    /// A draft thread; its id and its first comment's derive from `request_id`.
    fn open_thread(&mut self, caller: &Caller, input: OpenThread) -> Result<Ack, ApiError> {
        let author = author(caller)?;
        let (_, handle) = self.job_handle(&input.job)?;
        let event = Event::ThreadOpened {
            thread: ThreadId(derived("thread", &input.request_id)),
            comment: CommentId(derived("comment", &input.request_id)),
            anchor: anchor(input.anchor)?,
            body: input.body,
        };
        self.submit(&handle, author, event)
    }
    fn reply(&mut self, caller: &Caller, input: Reply) -> Result<Ack, ApiError> {
        let author = author(caller)?;
        let (_, handle) = self.job_handle(&input.job)?;
        let event = Event::Replied {
            comment: CommentId(derived("comment", &input.request_id)),
            thread: ThreadId(id(&input.thread, "thread")?),
            body: input.body,
        };
        self.submit(&handle, author, event)
    }
    fn resolve(&mut self, caller: &Caller, input: Resolve) -> Result<Ack, ApiError> {
        let author = author(caller)?;
        let (_, handle) = self.job_handle(&input.job)?;
        let event = Event::ThreadResolved {
            thread: ThreadId(id(&input.thread, "thread")?),
            resolved: input.resolved,
        };
        self.submit(&handle, author, event)
    }
    fn promote_finding(&mut self, caller: &Caller, input: PromoteFinding) -> Result<Ack, ApiError> {
        let author = author(caller)?;
        let (_, handle) = self.job_handle(&input.job)?;
        let event = Event::FindingPromoted {
            finding: finding(&input.finding)?,
            thread: ThreadId(derived("promote", &input.request_id)),
            comment: CommentId(derived("comment", &input.request_id)),
        };
        self.submit(&handle, author, event)
    }
    fn dismiss_finding(&mut self, caller: &Caller, input: DismissFinding) -> Result<Ack, ApiError> {
        let author = author(caller)?;
        let (_, handle) = self.job_handle(&input.job)?;
        let event = Event::FindingDismissed {
            finding: finding(&input.finding)?,
            dismissed: input.dismissed,
        };
        self.submit(&handle, author, event)
    }
    /// Byte-for-byte what a `RequestChanges` now would deliver (the same `render_feedback`
    /// the policy uses).
    fn preview_feedback(
        &mut self,
        caller: &Caller,
        input: PreviewFeedback,
    ) -> Result<FeedbackText, ApiError> {
        let (_, handle) = self.job_handle(&input.job)?;
        let note = input.note;
        let (text, comments) = handle.read(&mut self.deps, move |l| {
            let views = l.views();
            (
                views.preview_feedback(&note),
                views.review().feedback(None).len() as u32,
            )
        });
        Ok(FeedbackText { text, comments })
    }
    /// A verdict on the tree the human looked at; a newer head refuses it (`StaleHead`).
    fn decide(&mut self, caller: &Caller, input: Decide) -> Result<Ack, ApiError> {
        let author = author(caller)?;
        let (_, handle) = self.job_handle(&input.job)?;
        let event = Event::Decided {
            decision: DecisionId(derived("decision", &input.request_id)),
            tree: input.tree.as_deref().map(|t| tree(t, "tree")).transpose()?,
            verdict: decision(input.verdict),
            note: input.note,
        };
        self.submit(&handle, author, event)
    }
    /// Merges the approved head. Without a current approval of exactly `tree`, `StaleHead`;
    /// the ledger checks again on the sequencer, so an approval revoked meanwhile fails too.
    fn merge(&mut self, caller: &Caller, input: MergeJob) -> Result<RunRef, ApiError> {
        let author = author(caller)?;
        let (_, handle) = self.job_handle(&input.job)?;
        let wanted = tree(&input.tree, "tree")?;
        let (token, head) = handle.read(&mut self.deps, |l| {
            let review = l.views().review();
            (
                review.approved_head(),
                review.head().map(|h| h.snapshot.tree.as_str().to_owned()),
            )
        });
        let stale = || ApiError::StaleHead { head: head.clone() };
        let token = token.filter(|t| t.tree() == &wanted).ok_or_else(stale)?;
        let run = RunId(Id128::derive("merge", wanted.as_str().as_bytes()));
        let request = Event::RunRequested {
            run,
            purpose: RunPurpose::Merge(token),
        };
        match handle.submit(author, request) {
            Err(LedgerError::Rejected(Rejected::NotApproved)) => Err(stale()),
            Err(e) => Err(ledger_error(e)),
            Ok(_) => Ok(RunRef {
                job: input.job,
                run: run.0.to_string(),
            }),
        }
    }
    /// One job per chosen agent, each in its own worktree of `repo` at `base` (default:
    /// `HEAD`), merging into the branch checked out there. Several agents share a group,
    /// for side-by-side comparison. Ids derive from `request_id`, so a retry is harmless.
    fn start_jobs(&mut self, caller: &Caller, input: StartJobs) -> Result<Started, ApiError> {
        let author = author(caller)?;
        let repo = PathBuf::from(&input.repo);
        let base = git::resolve(&repo, input.base.as_deref().unwrap_or("HEAD")).map_err(|e| {
            ApiError::BadInput {
                path: "base".into(),
                what: e.to_string(),
            }
        })?;
        let target = git::current_branch(&repo).unwrap_or_else(|| "main".into());
        let group = (input.agents.len() > 1).then(|| derived("group", &input.request_id));
        let mut jobs = Vec::new();
        for (i, choice) in input.agents.iter().enumerate() {
            let job = JobId(derived("job", &format!("{}\0{i}", input.request_id)));
            let at = self
                .host
                .config
                .data_root
                .join("worktrees")
                .join(job.0.to_string());
            let worktree = git::create_worktree(&repo, &base, job, &at).map_err(internal)?;
            let info = JobInfo {
                job,
                title: input.title.clone(),
                repo: repo.clone(),
                base: base.clone(),
                target: target.clone(),
                worktree,
                group,
                origin: JobOrigin::Launched,
            };
            self.host.create_job(info).map_err(internal)?;
            let handle = self
                .host
                .job(job)
                .ok_or_else(|| internal("the job did not open"))?;
            let launch = AgentLaunch {
                cli: agent_cli(choice.agent),
                model: choice.model.clone().map(ModelId),
                prompt: input.prompt.clone(),
                resume: None,
            };
            let run = RunId(Id128::derive("agent", &job.0.0.to_le_bytes()));
            self.submit(
                &handle,
                author.clone(),
                Event::RunRequested {
                    run,
                    purpose: RunPurpose::Agent(launch),
                },
            )?;
            jobs.push(job.0.to_string());
        }
        Ok(Started { jobs })
    }
    /// A transcript written before argus watched it becomes a job of its own, read once
    /// (`RunPurpose::Import`). Job and run ids derive from the file's absolute path, so a
    /// second import of it is the same job. Nothing runs in the repository, so the job's
    /// worktree is the repository itself: the session's edits inside it are the job's.
    fn import(&mut self, caller: &Caller, input: ImportTranscript) -> Result<RunRef, ApiError> {
        let author = author(caller)?;
        let transcript =
            std::fs::canonicalize(&input.transcript).map_err(|e| ApiError::BadInput {
                path: "transcript".into(),
                what: e.to_string(),
            })?;
        let repo = PathBuf::from(&input.repo);
        let base = git::resolve(&repo, "HEAD").map_err(|e| ApiError::BadInput {
            path: "repo".into(),
            what: e.to_string(),
        })?;
        let target = git::current_branch(&repo).unwrap_or_else(|| "main".into());
        let job = JobId(derived("import", &transcript.to_string_lossy()));
        let title = input.title.unwrap_or_else(|| {
            transcript
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
        let info = JobInfo {
            job,
            title,
            repo: repo.clone(),
            base,
            target,
            worktree: repo,
            group: None,
            origin: JobOrigin::Imported {
                transcript: transcript.clone(),
            },
        };
        self.host.create_job(info).map_err(internal)?;
        let handle = self
            .host
            .job(job)
            .ok_or_else(|| internal("the job did not open"))?;
        let run = RunId(Id128::derive("import", &job.0.0.to_le_bytes()));
        let purpose = RunPurpose::Import {
            transcript,
            cli: agent_cli(input.agent),
        };
        self.submit(&handle, author, Event::RunRequested { run, purpose })?;
        Ok(RunRef {
            job: job.0.to_string(),
            run: run.0.to_string(),
        })
    }
    /// Bytes for the run's terminal, recorded first (`RunInput`), typed once.
    fn send_input(&mut self, caller: &Caller, input: SendInput) -> Result<Ack, ApiError> {
        let author = author(caller)?;
        let (_, handle) = self.job_handle(&input.job)?;
        let event = Event::RunInput {
            input: InputId(derived("input", &input.request_id)),
            run: RunId(id(&input.run, "run")?),
            bytes: input.text.into_bytes(),
        };
        self.submit(&handle, author, event)
    }
    fn answer_permission(
        &mut self,
        caller: &Caller,
        input: AnswerPermission,
    ) -> Result<Ack, ApiError> {
        let author = author(caller)?;
        let (_, handle) = self.job_handle(&input.job)?;
        let run = RunId(id(&input.run, "run")?);
        let (cli, waiting) = handle.read(&mut Vec::new(), move |l| {
            let cli = l.views().runs().get(&run).map(|r| match &r.purpose {
                RunPurpose::Agent(launch) => Some(launch.cli),
                _ => None,
            });
            let waiting = l.views().progress().permission(&run);
            (
                cli,
                waiting.map(|(at, asked)| (at, asked.map(|a| a.name.clone()))),
            )
        });
        let cli = cli
            .ok_or_else(|| ApiError::NotFound {
                what: format!("run {}", run.0),
            })?
            .ok_or_else(|| ApiError::Rejected {
                what: "only an agent run asks for permission".into(),
            })?;
        let answer = match input.answer {
            argus_api::vm::PermissionAnswer::Allow => argus_core::command::PermissionAnswer::Allow,
            argus_api::vm::PermissionAnswer::AllowAlways => {
                argus_core::command::PermissionAnswer::AllowAlways
            }
            argus_api::vm::PermissionAnswer::Deny => argus_core::command::PermissionAnswer::Deny,
        };
        let tool = match waiting {
            Some((at, tool)) if at == UnixMillis(input.since_ms) => tool,
            _ => {
                return Err(ApiError::Rejected {
                    what: "the agent no longer waits at this permission prompt".into(),
                });
            }
        };
        let bytes =
            argus_core::plan::permission_input(cli, tool.as_ref(), answer).ok_or_else(|| {
                ApiError::Rejected {
                    what: format!("argus has no safe key for {answer:?} at this prompt"),
                }
            })?;
        // One input per prompt, whatever the answer: the first one stands.
        let prompt = format!("{}:{}", run.0, input.since_ms);
        let event = Event::RunInput {
            input: InputId(derived("permission", &prompt)),
            run,
            bytes,
        };
        self.submit(&handle, author, event)
    }
    fn cancel_run(&mut self, caller: &Caller, input: RunRef) -> Result<Ack, ApiError> {
        let author = author(caller)?;
        let run = RunId(id(&input.run, "run")?);
        let (_, handle) = self.job_handle(&input.job)?;
        self.submit(&handle, author, Event::RunCancelRequested { run })
    }
    /// A new task (no `task`) needs a title; its key derives from who adds it, the
    /// parent, and the title, so a retried `argus task add` adds nothing. An agent edits
    /// only the tasks it wrote last; it may add new ones under any parent.
    fn set_task(&mut self, caller: &Caller, input: SetTask) -> Result<TaskSaved, ApiError> {
        let author = author(caller)?;
        let (_, handle) = self.job_handle(&input.job)?;
        let parent = input
            .parent
            .as_deref()
            .map(|p| id(p, "parent").map(TaskKey))
            .transpose()?;
        let weight = input
            .weight
            .map(|w| {
                std::num::NonZeroU32::new(w)
                    .map(Weight)
                    .ok_or_else(|| ApiError::BadInput {
                        path: "weight".into(),
                        what: "a weight is at least 1".into(),
                    })
            })
            .transpose()?;
        let task = match &input.task {
            Some(task) => TaskKey(id(task, "task")?),
            None => {
                let Some(title) = &input.title else {
                    return Err(ApiError::BadInput {
                        path: "title".into(),
                        what: "a new task needs a title".into(),
                    });
                };
                let by = match author {
                    Author::Agent(run) => run.0.to_string(),
                    _ => "human".into(),
                };
                let parent = parent.map_or(String::new(), |p| p.0.to_string());
                TaskKey(Id128::derive(
                    "task",
                    format!("{by}\0{parent}\0{title}").as_bytes(),
                ))
            }
        };
        if let Author::Agent(run) = author {
            let by = handle.read(&mut Vec::new(), move |l| {
                l.views().progress().task(&task).map(|t| t.by)
            });
            if by.is_some_and(|by| by != progress::PlanAuthor::Agent(run)) {
                return Err(ApiError::Forbidden {
                    op: "set_task".into(),
                });
            }
        }
        let patch = TaskPatch {
            // A new task without a parent is a root; an edit without one keeps its place.
            parent: match (parent, &input.task) {
                (Some(p), _) => Some(Some(p)),
                (None, None) => Some(None),
                (None, Some(_)) => None,
            },
            title: input.title,
            weight,
            state: input.status.map(task_state),
        };
        self.submit(&handle, author, Event::TaskSet { task, patch })?;
        Ok(TaskSaved {
            task: task.0.to_string(),
        })
    }
    /// A Claude Code hook payload from inside a run, appended verbatim as one record of
    /// that run's hook log. Only the agent itself may send one.
    fn hook(&mut self, caller: &Caller, input: HookPayload) -> Result<Ack, ApiError> {
        let Author::Agent(run) = author(caller)? else {
            return Err(ApiError::Forbidden { op: "hook".into() });
        };
        let owner = self.host.job_ids().into_iter().find_map(|job| {
            let handle = self.host.job(job)?;
            let attempt = handle.read(&mut Vec::new(), move |l| {
                l.views()
                    .runs()
                    .get(&run)
                    .map(|r| r.attempts.last().map(|a| a.attempt))
            })?;
            Some((handle, attempt))
        });
        let (handle, attempt) = match owner {
            Some((handle, Some(attempt))) => (handle, attempt),
            Some((_, None)) => {
                return Err(ApiError::NotFound {
                    what: format!("a started attempt of run {}", run.0),
                });
            }
            None => {
                return Err(ApiError::NotFound {
                    what: format!("run {}", run.0),
                });
            }
        };
        let origin = SourceOrigin::Hook;
        let meta = SourceMeta {
            id: SourceMeta::derive_id(run, attempt, &origin),
            run,
            attempt,
            kind: SourceKind::ClaudeHook,
            origin,
        };
        crate::ledger_thread::record(&handle.sender(), meta, input.body.into_bytes())
            .map_err(internal)?;
        Ok(Ack { duplicate: false })
    }
    fn bookmark(&mut self, caller: &Caller, input: Bookmark) -> Result<Ack, ApiError> {
        let author = author(caller)?;
        let (_, handle) = self.job_handle(&input.job)?;
        let at = FactId::parse(&input.fact).ok_or_else(|| ApiError::BadInput {
            path: "fact".into(),
            what: format!("not a fact id: {:?}", input.fact),
        })?;
        let kind = match input.kind {
            BookmarkKind::Idea => event::BookmarkKind::Idea,
            BookmarkKind::Improvement => event::BookmarkKind::Improvement,
            BookmarkKind::Pitfall => event::BookmarkKind::Pitfall,
            BookmarkKind::Exemplar => event::BookmarkKind::Exemplar,
        };
        let event = Event::Bookmarked {
            bookmark: BookmarkId(derived("bookmark", &input.request_id)),
            at,
            kind,
            note: input.note,
        };
        self.submit(&handle, author, event)
    }
    /// Counters over the whole hours inside the period, from every job's logs. Numbers are
    /// strings (they can pass 2^53); `exact` is false when an end falls inside an hour,
    /// whose events are then left out.
    fn stats(&mut self, caller: &Caller, input: StatsQuery) -> Result<StatsTable, ApiError> {
        let tz = self.host.config.tz;
        let period =
            Period::parse(&input.period, clock::now(), tz).ok_or_else(|| ApiError::BadInput {
                path: "period".into(),
                what: format!("not a period: {:?}", input.period),
            })?;
        let by = match input.group_by {
            GroupBy::Agent => stats::GroupBy::Agent,
            GroupBy::Model => stats::GroupBy::Model,
            GroupBy::Job => stats::GroupBy::Job,
            GroupBy::Day => stats::GroupBy::Day,
            GroupBy::Tool => stats::GroupBy::Tool,
        };
        let analytics = self.host.store.analytics().map_err(ledger_error)?;
        let rows = analytics
            .slice(&period, by, tz)
            .into_iter()
            .map(|row| {
                let c = row.counters;
                StatsRow {
                    key: row.key,
                    runs: row.runs,
                    prompts: c.prompts.to_string(),
                    tool_calls: c.tool_calls.to_string(),
                    tool_errors: c.tool_errors.to_string(),
                    input_tokens: c.input_tokens.to_string(),
                    output_tokens: c.output_tokens.to_string(),
                    human_inputs: c.human_inputs.to_string(),
                }
            })
            .collect();
        Ok(StatsTable {
            period_from_ms: period.from.0,
            period_to_ms: period.to.0,
            exact: period.hours().1,
            rows,
        })
    }
    /// Proposed candidates, oldest answer first. Evidence reads `<job>/<fact>`.
    fn candidates(&mut self, caller: &Caller, input: Empty) -> Result<Candidates, ApiError> {
        let meta = self.meta_handle()?;
        let candidates = meta.read(&mut self.deps, |l| {
            l.views()
                .insights()
                .open()
                .map(|c| Candidate {
                    id: c.id.to_string(),
                    name: c.raw.name.clone(),
                    description: c.raw.description.clone(),
                    why: c.raw.why.clone(),
                    body: c.raw.body.clone(),
                    evidence: c
                        .raw
                        .evidence
                        .iter()
                        .map(|e| match &e.ledger {
                            LedgerRef::Job(job) => format!("{}/{}", job.0, e.fact),
                            LedgerRef::Meta => format!("meta/{}", e.fact),
                        })
                        .collect(),
                })
                .collect()
        });
        Ok(Candidates { candidates })
    }
    /// The prompt is built now, from every job's moments in the period, and stored in the
    /// request verbatim; a retry with the same request id asks nothing new.
    fn request_insights(
        &mut self,
        caller: &Caller,
        input: RequestInsights,
    ) -> Result<RunRef, ApiError> {
        let author = author(caller)?;
        let meta = self.meta_handle()?;
        let period =
            Period::parse(&input.period, clock::now(), self.host.config.tz).ok_or_else(|| {
                ApiError::BadInput {
                    path: "period".into(),
                    what: format!("not a period: {:?}", input.period),
                }
            })?;
        let model = model_choice(input.model)?;
        let skills = existing_skills(&self.host.config.skill_dirs);
        let prompt = self
            .host
            .store
            .insight_prompt(&period, &skills)
            .map_err(ledger_error)?;
        let run = RunId(derived("insight", &input.request_id));
        let llm = event::LlmCall { model, prompt };
        let purpose = RunPurpose::Insight { period, llm };
        self.submit(&meta, author, Event::RunRequested { run, purpose })?;
        Ok(RunRef {
            job: String::new(),
            run: run.0.to_string(),
        })
    }
    /// Writes `<target>/<name>/SKILL.md` with the human's name and body; the candidate's
    /// description becomes the skill's. `target` must be absolute: the host's working
    /// directory means nothing to the person who typed it.
    fn accept_candidate(
        &mut self,
        caller: &Caller,
        input: AcceptCandidate,
    ) -> Result<RunRef, ApiError> {
        let author = author(caller)?;
        let meta = self.meta_handle()?;
        let name = SkillName::parse(&input.name).ok_or_else(|| ApiError::BadInput {
            path: "name".into(),
            what: format!(
                "not a skill name (lowercase words and hyphens): {:?}",
                input.name
            ),
        })?;
        let target = PathBuf::from(&input.target);
        if !target.is_absolute() {
            return Err(ApiError::BadInput {
                path: "target".into(),
                what: format!("not an absolute directory: {:?}", input.target),
            });
        }
        if input.body.trim().is_empty() {
            return Err(ApiError::BadInput {
                path: "body".into(),
                what: "a skill needs a body".into(),
            });
        }
        let run = RunId(derived("skill", &input.request_id));
        let (id, raw) = self.candidate(&meta, &input.candidate, Some(run))?;
        let draft = event::SkillDraft {
            from: Some(id),
            name,
            description: raw.description,
            body: input.body,
            target,
        };
        let purpose = RunPurpose::WriteSkill(draft);
        self.submit(&meta, author, Event::RunRequested { run, purpose })?;
        Ok(RunRef {
            job: String::new(),
            run: run.0.to_string(),
        })
    }
    fn dismiss_candidate(&mut self, caller: &Caller, input: CandidateRef) -> Result<Ack, ApiError> {
        let author = author(caller)?;
        let meta = self.meta_handle()?;
        let (candidate, _) = self.candidate(&meta, &input.candidate, None)?;
        self.submit(&meta, author, Event::CandidateDismissed { candidate })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    use argus_api::{ApiError, Caller};
    use argus_json::{Json, parse};

    use crate::Host;
    use argus_core::source::SourceKind;

    use super::CLIP_CHARS;

    fn scratch() -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        std::env::temp_dir().join(format!(
            "argus-handler-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = crate::proc::command("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    /// A host over a fresh store, and a repository on `main` with one commit.
    /// A repository with one commit on `main`.
    fn repo_in(root: &Path) -> PathBuf {
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", "base"]);
        repo
    }

    fn host() -> (Host, PathBuf, PathBuf) {
        let root = scratch();
        let repo = repo_in(&root);
        let host = Host::start(crate::tests::config(root.join("data"))).unwrap();
        (host, root, repo)
    }

    fn call(host: &Host, caller: &Caller, op: &str, input: &str) -> Result<Json, ApiError> {
        host.call(caller, op, &parse(input.as_bytes()).unwrap())
    }

    fn text<'a>(v: &'a Json, path: &[&str]) -> &'a str {
        let mut at = v;
        for key in path {
            at = at
                .get(key)
                .unwrap_or_else(|| panic!("no {key} in {}", argus_json::write(at)));
        }
        at.as_str().unwrap()
    }

    /// Starts one Codex job (Codex cannot run yet, so no process starts) and returns its id.
    fn start(host: &Host, repo: &Path, request: &str) -> String {
        let input = format!(
            r#"{{"request_id":"{request}","repo":"{}","base":null,"title":"fix the gate","prompt":"go","agents":[{{"agent":"Codex","model":null}}]}}"#,
            repo.display()
        );
        let started = call(host, &Caller::Local, "start_jobs", &input).unwrap();
        let Some(Json::Arr(jobs)) = started.get("jobs") else {
            panic!("{}", argus_json::write(&started))
        };
        assert_eq!(jobs.len(), 1);
        jobs[0].as_str().unwrap().to_owned()
    }

    #[test]
    fn starting_a_job_makes_its_worktree_and_shows_it_in_the_overview() {
        let (host, root, repo) = host();
        let job = start(&host, &repo, "req-1");
        let worktree = root.join("data").join("worktrees").join(&job);
        assert_eq!(
            git(&worktree, &["rev-parse", "--abbrev-ref", "HEAD"]),
            format!("argus/{job}")
        );
        assert_eq!(
            git(&worktree, &["rev-parse", "HEAD"]),
            git(&repo, &["rev-parse", "main"])
        );
        // A retried request is the same job.
        assert_eq!(start(&host, &repo, "req-1"), job);

        let overview = call(&host, &Caller::Local, "overview", "{}").unwrap();
        let Some(Json::Arr(cards)) = overview.get("jobs") else {
            panic!("{}", argus_json::write(&overview))
        };
        assert_eq!(cards.len(), 1);
        assert_eq!(text(&cards[0], &["job"]), job);
        assert_eq!(text(&cards[0], &["title"]), "fix the gate");
        assert_eq!(text(&cards[0], &["state", "kind"]), "Working");
        host.shutdown();
    }

    #[test]
    fn typed_input_and_cancels_are_recorded_for_the_run() {
        let (host, _root, repo) = host();
        let job = start(&host, &repo, "req-2");
        // The agent run's id derives from its job (Codex fails at once, so the overview
        // no longer lists it as active).
        let job_id = argus_core::ids::Id128::parse(&job).unwrap();
        let run = argus_core::ids::Id128::derive("agent", &job_id.0.to_le_bytes()).to_string();
        let input = format!(r#"{{"request_id":"in-1","job":"{job}","run":"{run}","text":"y\r"}}"#);
        let ack = call(&host, &Caller::Local, "send_input", &input).unwrap();
        assert_eq!(ack.get("duplicate"), Some(&Json::Bool(false)));
        let again = call(&host, &Caller::Local, "send_input", &input).unwrap();
        assert_eq!(again.get("duplicate"), Some(&Json::Bool(true)));
        let cancel = format!(r#"{{"job":"{job}","run":"{run}"}}"#);
        call(&host, &Caller::Local, "cancel_run", &cancel).unwrap();

        let id: argus_core::ids::JobId =
            argus_core::ids::JobId(argus_core::ids::Id128::parse(&job).unwrap());
        let run_id = argus_core::ids::RunId(argus_core::ids::Id128::parse(&run).unwrap());
        let handle = host.inner.jobs.lock().unwrap()[&id].0.clone();
        let (cancelled, typed) = handle.read(&mut Vec::new(), move |l| {
            let cancelled = l.views().runs().get(&run_id).unwrap().cancel_requested;
            let typed = l
                .views()
                .timeline()
                .range(
                    argus_core::ids::UnixMillis(0),
                    argus_core::ids::UnixMillis(i64::MAX),
                )
                .filter(|(_, _, i)| {
                    matches!(i.kind, argus_core::views::timeline::ItemKind::HumanInput)
                })
                .count();
            (cancelled, typed)
        });
        assert!(cancelled);
        assert_eq!(typed, 1);
        host.shutdown();
    }

    #[test]
    fn a_permission_answer_is_typed_once_and_only_into_the_prompt_it_answers() {
        use std::os::unix::fs::PermissionsExt;
        let root = scratch();
        let repo = repo_in(&root);
        // Stands in for Claude Code: it stays up and reads what is typed. Nothing billed runs.
        let agent = root.join("claude");
        std::fs::write(&agent, "#!/bin/sh\nexec cat >/dev/null\n").unwrap();
        std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut config = crate::tests::config(root.join("data"));
        config.tools.claude = agent;
        let host = Host::start(config).unwrap();
        let input = format!(
            r#"{{"request_id":"req-p","repo":"{}","base":null,"title":"t","prompt":"go","agents":[{{"agent":"Claude","model":null}},{{"agent":"Codex","model":null}}]}}"#,
            repo.display()
        );
        let started = call(&host, &Caller::Local, "start_jobs", &input).unwrap();
        let Some(Json::Arr(jobs)) = started.get("jobs") else {
            panic!("{}", argus_json::write(&started))
        };
        let [claude, codex] = [0, 1].map(|i| jobs[i].as_str().unwrap().to_owned());
        let run_of = |job: &str| {
            let id = argus_core::ids::Id128::parse(job).unwrap();
            argus_core::ids::RunId(argus_core::ids::Id128::derive("agent", &id.0.to_le_bytes()))
        };
        let run = run_of(&claude);
        let answer = |job: &str, since: i64, answer: &str| {
            let input = format!(
                r#"{{"job":"{job}","run":"{}","since_ms":{since},"answer":"{answer}"}}"#,
                run_of(job).0
            );
            call(&host, &Caller::Local, "answer_permission", &input)
        };
        let rejected = |r: Result<Json, ApiError>| matches!(r, Err(ApiError::Rejected { .. }));
        let duplicate = |r: Result<Json, ApiError>| r.unwrap().get("duplicate").cloned();

        wait_started(&host, &claude, run);
        assert!(
            rejected(answer(&claude, 0, "Allow")),
            "nothing asks for permission yet"
        );

        let caller = Caller::Agent {
            run: run.0.to_string(),
        };
        let id = argus_core::ids::JobId(argus_core::ids::Id128::parse(&claude).unwrap());
        let handle = host.inner.jobs.lock().unwrap()[&id].0.clone();
        // A permission prompt, and when it appeared: what a screen would send back.
        let ask = |tool: &str, command: &str| {
            let body = format!(
                r#"{{"hook_event_name":"PermissionRequest","tool_name":"{tool}","tool_input":{{"command":"{command}"}}}}"#
            );
            let input = Json::Obj(vec![("body".into(), Json::str(body))]);
            host.call(&caller, "hook", &input).unwrap();
            handle
                .read(&mut Vec::new(), move |l| {
                    l.views().progress().permission(&run).map(|p| p.0)
                })
                .expect("the agent waits for a permission")
                .0
        };
        // What the screens show of the prompt.
        let shown = || {
            let overview = call(&host, &Caller::Local, "overview", "{}").unwrap();
            let Json::Arr(jobs) = get(&overview, "jobs") else {
                panic!()
            };
            let card = jobs.iter().find(|j| text(j, &["job"]) == claude).unwrap();
            let Json::Arr(agents) = get(card, "agents") else {
                panic!()
            };
            argus_json::write(get(get(&agents[0], "activity"), "wait"))
        };
        // The agent's transcript says the human stopped it, so no prompt is left.
        let interrupted = |uuid: &str| {
            use std::io::Write;
            let dir = root.join("data/home/.claude/projects/w");
            std::fs::create_dir_all(&dir).unwrap();
            let mut log = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join(format!("{}.jsonl", run.0)))
                .unwrap();
            let line = format!(
                r#"{{"type":"user","uuid":"{uuid}","timestamp":"2100-01-01T00:00:00.000Z","message":{{"role":"user","content":[{{"type":"text","text":"[Request interrupted by user for tool use]"}}]}}}}"#
            );
            writeln!(log, "{line}").unwrap();
            until(&host, &claude, move |l| {
                l.views().progress().permission(&run).is_none()
            });
        };
        let first = ask("Bash", "git push --force");
        assert_eq!(
            shown(),
            r#"{"kind":"Permission","tool":"Bash","input":"{\"command\":\"git push --force\"}","prompts":1,"can_allow":true}"#
        );
        assert!(rejected(answer(&claude, first - 1, "Allow")));
        assert!(rejected(answer(&claude, first, "AllowAlways")));
        assert!(rejected(answer(&codex, first, "Allow")));
        assert_eq!(
            duplicate(answer(&claude, first, "Allow")),
            Some(Json::Bool(false))
        );
        // A second tap, even on the other button, types nothing: by now the agent may be
        // showing another prompt.
        for again in ["Allow", "Deny"] {
            assert_eq!(
                duplicate(answer(&claude, first, again)),
                Some(Json::Bool(true))
            );
        }

        interrupted("i-1");
        assert_eq!(shown(), r#"{"kind":"Interrupted"}"#);
        let second = ask("AskUserQuestion", "which?");
        assert_ne!(second, first);
        assert!(
            rejected(answer(&claude, first, "Allow")),
            "an old screen must not answer the next prompt"
        );
        // 1 may be any answer in this menu, so it is not offered or typed; Escape is safe.
        assert!(
            shown().ends_with(r#""prompts":1,"can_allow":false}"#),
            "{}",
            shown()
        );
        assert!(rejected(answer(&claude, second, "Allow")));
        assert_eq!(
            duplicate(answer(&claude, second, "Deny")),
            Some(Json::Bool(false))
        );
        let unknown_run = format!(
            r#"{{"job":"{claude}","run":"0f8fad5d-d9cb-469f-a165-70867728950e","since_ms":{second},"answer":"Allow"}}"#
        );
        assert!(matches!(
            call(&host, &Caller::Local, "answer_permission", &unknown_run),
            Err(ApiError::NotFound { .. })
        ));

        // Two prompts: the one on screen may be either, so neither can be allowed.
        interrupted("i-2");
        let third = ask("Bash", "ls");
        assert_eq!(ask("Bash", "rm -rf build"), third);
        assert_eq!(
            shown(),
            r#"{"kind":"Permission","tool":null,"input":null,"prompts":2,"can_allow":false}"#
        );
        assert!(rejected(answer(&claude, third, "Allow")));

        let typed: Vec<String> = handle.read(&mut Vec::new(), |l| {
            l.views()
                .timeline()
                .range(
                    argus_core::ids::UnixMillis(0),
                    argus_core::ids::UnixMillis(i64::MAX),
                )
                .filter(|(_, _, i)| {
                    matches!(i.kind, argus_core::views::timeline::ItemKind::HumanInput)
                })
                .map(|(_, _, i)| i.title.clone())
                .collect()
        });
        assert_eq!(typed, ["1", "\u{1b}"]);
        host.shutdown();
    }

    /// A stand-in for Claude Code that asks its folder-trust question the way 2.1.329
    /// does, reports the keys it gets in its transcript, and later prints the question
    /// again, as an agent reading about it could.
    #[test]
    fn the_folder_trust_question_is_answered_once_and_recorded_as_the_hosts_keys() {
        use argus_core::JobLedger;
        use argus_core::ids::UnixMillis;
        use std::os::unix::fs::PermissionsExt;
        let root = scratch();
        let repo = repo_in(&root);
        let logs = root.join("data/home/.claude/projects/w");
        std::fs::create_dir_all(&logs).unwrap();
        let agent = root.join("claude");
        let script = r#"#!/bin/sh
stty raw -echo
menu() {
  printf '\033[38;5;220m────\033[39m\r\n\033[2GAccessing\033[12Gworkspace:\r\n\033[2G/w\r\n'
  printf '\033[2G❯\033[4GNo,\033[8Gexit\r\n\033[4GYes,\033[9GI\033[11Gtrust\033[17Gthis\033[22Gfolder\r\n'
  printf '\033[2GEnter to confirm · Esc to cancel\r\n'
}
keys() { dd bs=1 count="$1" 2>/dev/null | od -An -tx1 | tr -d ' \n'; }
menu
first=$(keys 3)
printf ' \033[4GNo, exit\r\n\033[38;5;153m❯\033[4GYes, I trust this folder\033[39m\r\n'
second=$(keys 1)
menu
printf '{"type":"user","uuid":"k","message":{"role":"user","content":"%s %s"}}\n' "$first" "$second" > "LOGS/$ARGUS_RUN.jsonl"
third=$(keys 1)
printf '{"type":"user","uuid":"k2","message":{"role":"user","content":"then %s"}}\n' "$third" >> "LOGS/$ARGUS_RUN.jsonl"
exec cat >/dev/null
"#;
        std::fs::write(&agent, script.replace("LOGS", &logs.display().to_string())).unwrap();
        std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut config = crate::tests::config(root.join("data"));
        config.tools.claude = agent;
        let host = Host::start(config).unwrap();
        let input = format!(
            r#"{{"request_id":"req-t","repo":"{}","base":null,"title":"t","prompt":"go","agents":[{{"agent":"Claude","model":null}}]}}"#,
            repo.display()
        );
        let started = call(&host, &Caller::Local, "start_jobs", &input).unwrap();
        let Some(Json::Arr(jobs)) = started.get("jobs") else {
            panic!()
        };
        let job = jobs[0].as_str().unwrap().to_owned();
        let id = argus_core::ids::Id128::parse(&job).unwrap();
        let run = argus_core::ids::Id128::derive("agent", &id.0.to_le_bytes()).to_string();

        let all = |l: &JobLedger| -> Vec<(String, String)> {
            let (from, to) = (UnixMillis(0), UnixMillis(i64::MAX));
            let items = l.views().timeline().range(from, to);
            items
                .map(|(_, _, i)| (format!("{:?}", i.lane), i.title.clone()))
                .collect()
        };
        let said = move |text: &'static str| {
            move |l: &JobLedger| all(l).iter().any(|(_, title)| title == text)
        };
        // Down, then Enter once "Yes" was selected.
        until(&host, &job, said("1b5b42 0d"));
        // The same question again is not argus's to answer: only the human's key arrives.
        let typed = format!(r#"{{"request_id":"h","job":"{job}","run":"{run}","text":"x"}}"#);
        call(&host, &Caller::Local, "send_input", &typed).unwrap();
        until(&host, &job, said("then 78"));

        let handle = host.inner.jobs.lock().unwrap()[&argus_core::ids::JobId(id)]
            .0
            .clone();
        let items = handle.read(&mut Vec::new(), move |l| all(l));
        let pressed: Vec<_> = items
            .iter()
            .filter(|(_, title)| title.starts_with("pressed"))
            .collect();
        assert_eq!(pressed.len(), 2, "{items:?}");
        assert!(
            pressed.iter().all(|(lane, _)| lane == "Host"),
            "{pressed:?}"
        );
        let human: Vec<_> = items.iter().filter(|(lane, _)| lane == "Human").collect();
        assert!(human.iter().any(|(_, title)| title == "x"), "{human:?}");
        let stats = host.inner.store.analytics().unwrap();
        let job_stats = &stats.jobs[&argus_core::ids::JobId(id)];
        let inputs: u64 = job_stats
            .runs
            .values()
            .flat_map(|r| r.hours.values())
            .map(|c| c.human_inputs)
            .sum();
        assert_eq!(inputs, 1, "only the human's own key counts as their work");
        host.shutdown();
    }

    #[test]
    fn only_plan_rows_that_set_task_can_change_have_a_key() {
        use super::{PlanStatus, plan_rows, progress};
        use argus_core::ids::RunId;
        let run = RunId(argus_core::ids::Id128(1));
        let item = ("write the test".to_owned(), PlanStatus::InProgress);
        let plan = progress::ObservedPlan {
            items: [("00000".to_owned(), item)].into(),
            changed_at: None,
        };
        let node = progress::PlanNode::Observed {
            run: &run,
            plan: &plan,
            share: progress::Share::new(0.0),
            counted: true,
        };
        let mut rows = Vec::new();
        plan_rows(&node, 0, &mut rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "write the test");
        assert_eq!(
            rows[0].key, None,
            "the agent's own plan is not argus's to edit"
        );
    }

    #[test]
    fn callers_are_who_they_say_and_ids_are_checked() {
        let (host, _root, repo) = host();
        let job = start(&host, &repo, "req-3");
        let agent = Caller::Agent {
            run: "0f8fad5d-d9cb-469f-a165-70867728950e".into(),
        };
        let input = format!(
            r#"{{"request_id":"in-1","job":"{job}","run":"0f8fad5d-d9cb-469f-a165-70867728950e","text":"x"}}"#
        );
        assert!(matches!(
            call(&host, &agent, "send_input", &input),
            Err(ApiError::Forbidden { .. })
        ));
        let bad = r#"{"job":"not-a-job","run":"also-not"}"#;
        assert!(matches!(
            call(&host, &Caller::Local, "cancel_run", bad),
            Err(ApiError::BadInput { .. })
        ));
        let unknown = r#"{"job":"0f8fad5d-d9cb-469f-a165-70867728950e","run":"0f8fad5d-d9cb-469f-a165-70867728950e"}"#;
        assert!(matches!(
            call(&host, &Caller::Local, "cancel_run", unknown),
            Err(ApiError::NotFound { .. })
        ));
        host.shutdown();
    }

    /// Edits the job's worktree and records a snapshot of it through the job's loop,
    /// the way the policy would; returns the head tree.
    fn head_after_edit(host: &Host, root: &Path, job: &str) -> String {
        use argus_core::event::{Author, Event, RunPurpose};
        use argus_core::ids::{Id128, JobId, RunId};
        let worktree = root.join("data").join("worktrees").join(job);
        std::fs::write(worktree.join("a.txt"), "one\ntwo\n").unwrap();
        let id = JobId(Id128::parse(job).unwrap());
        let handle = host.inner.job(id).unwrap();
        let run = RunId(Id128::derive("test-snapshot", job.as_bytes()));
        let request = Event::RunRequested {
            run,
            purpose: RunPurpose::Snapshot { after: None },
        };
        handle.submit(Author::Policy, request).unwrap();
        until(host, job, |l| l.views().review().head().is_some());
        handle.read(&mut Vec::new(), |l| {
            l.views()
                .review()
                .head()
                .map(|h| h.snapshot.tree.as_str().to_owned())
                .unwrap()
        })
    }

    #[test]
    fn a_verdict_on_the_head_then_a_merge_moves_the_target() {
        let (host, root, repo) = host();
        let job = start(&host, &repo, "req-merge");
        let tree = head_after_edit(&host, &root, &job);

        let stale = format!(
            r#"{{"request_id":"d-0","job":"{job}","tree":"{}","verdict":"Approve","note":""}}"#,
            "1".repeat(40)
        );
        match call(&host, &Caller::Local, "decide", &stale) {
            Err(ApiError::StaleHead { head }) => assert_eq!(head.as_deref(), Some(tree.as_str())),
            other => panic!("{other:?}"),
        }
        let early = format!(r#"{{"job":"{job}","tree":"{tree}"}}"#);
        assert!(matches!(
            call(&host, &Caller::Local, "merge", &early),
            Err(ApiError::StaleHead { .. })
        ));

        let approve = format!(
            r#"{{"request_id":"d-1","job":"{job}","tree":"{tree}","verdict":"Approve","note":"lgtm"}}"#
        );
        call(&host, &Caller::Local, "decide", &approve).unwrap();
        let merged = call(&host, &Caller::Local, "merge", &early).unwrap();
        assert_eq!(text(&merged, &["job"]), job);
        until(&host, &job, |l| {
            l.views().runs().iter().any(|(_, r)| {
                matches!(r.purpose, argus_core::event::RunPurpose::Merge(_))
                    && r.attempts.iter().any(|a| a.finished.is_some())
            })
        });
        assert_eq!(git(&repo, &["rev-parse", "main^{tree}"]), tree);
        assert_eq!(
            std::fs::read_to_string(repo.join("a.txt")).unwrap(),
            "one\ntwo\n"
        );
        host.shutdown();
    }

    #[test]
    fn threads_build_the_feedback_the_agent_would_receive() {
        let (host, root, repo) = host();
        let job = start(&host, &repo, "req-threads");
        let tree = head_after_edit(&host, &root, &job);
        let open = format!(
            r#"{{"request_id":"t-1","job":"{job}","anchor":{{"kind":"Code","tree":"{tree}","path":"a.txt","start":1,"end":1}},"body":"keep it"}}"#
        );
        call(&host, &Caller::Local, "open_thread", &open).unwrap();
        let thread = argus_core::ids::Id128::derive("thread", b"t-1").to_string();
        let reply = format!(
            r#"{{"request_id":"t-2","job":"{job}","thread":"{thread}","body":"and test it"}}"#
        );
        call(&host, &Caller::Local, "reply", &reply).unwrap();

        let preview = format!(r#"{{"job":"{job}","note":"Almost."}}"#);
        let text_of = |v: &Json| (text(v, &["text"]).to_owned(), v.get("comments").cloned());
        let (body, comments) =
            text_of(&call(&host, &Caller::Local, "preview_feedback", &preview).unwrap());
        assert_eq!(
            body,
            "Almost.\n\n- a.txt:1: keep it\n- a.txt:1: and test it\n"
        );
        assert_eq!(comments, Some(Json::Num(argus_json::Number::from_u64(2))));

        let resolve = format!(r#"{{"job":"{job}","thread":"{thread}","resolved":true}}"#);
        call(&host, &Caller::Local, "resolve", &resolve).unwrap();
        let (_, comments) =
            text_of(&call(&host, &Caller::Local, "preview_feedback", &preview).unwrap());
        assert_eq!(comments, Some(Json::Num(argus_json::Number::from_u64(0))));

        let bad = format!(
            r#"{{"request_id":"t-3","job":"{job}","anchor":{{"kind":"Code","tree":"{tree}","path":"../x","start":1,"end":1}},"body":"x"}}"#
        );
        assert!(matches!(
            call(&host, &Caller::Local, "open_thread", &bad),
            Err(ApiError::BadInput { .. })
        ));
        host.shutdown();
    }

    #[test]
    fn a_finding_can_be_dismissed_by_its_id() {
        let (host, _root, repo) = host();
        let job = start(&host, &repo, "req-finding");
        let finding = "src-0f8fad5d-d9cb-469f-a165-70867728950e:3.0#1";
        let dismiss = format!(r#"{{"job":"{job}","finding":"{finding}","dismissed":true}}"#);
        call(&host, &Caller::Local, "dismiss_finding", &dismiss).unwrap();
        let id = argus_core::ids::JobId(argus_core::ids::Id128::parse(&job).unwrap());
        let parsed = argus_core::ids::FindingId::parse(finding).unwrap();
        let dismissed = host.inner.job(id).unwrap().read(&mut Vec::new(), move |l| {
            l.views().review().is_dismissed(&parsed)
        });
        assert!(dismissed);
        let bad = format!(r#"{{"job":"{job}","finding":"nope","dismissed":true}}"#);
        assert!(matches!(
            call(&host, &Caller::Local, "dismiss_finding", &bad),
            Err(ApiError::BadInput { .. })
        ));
        host.shutdown();
    }

    fn get<'a>(v: &'a Json, key: &str) -> &'a Json {
        v.get(key)
            .unwrap_or_else(|| panic!("no {key} in {}", argus_json::write(v)))
    }

    #[test]
    fn a_job_shows_its_worktree_plan_and_head_and_a_new_cursor_after_each_change() {
        use argus_core::event::{Author, Event, TaskPatch};
        let (host, root, repo) = host();
        let job = start(&host, &repo, "req-job");
        let ask = format!(r#"{{"job":"{job}"}}"#);
        let first = call(&host, &Caller::Local, "job", &ask).unwrap();
        let detail = get(&first, "detail");
        assert_eq!(text(detail, &["card", "job"]), job);
        let worktree = root.join("data").join("worktrees").join(&job);
        assert_eq!(text(detail, &["worktree"]), worktree.display().to_string());
        assert_eq!(text(detail, &["base"]), git(&repo, &["rev-parse", "main"]));
        assert_eq!(get(detail, "head"), &Json::Null);
        assert_eq!(get(detail, "plan"), &Json::Arr(vec![]));

        let id = argus_core::ids::JobId(argus_core::ids::Id128::parse(&job).unwrap());
        let task = argus_core::ids::TaskKey(argus_core::ids::Id128(5));
        let patch = TaskPatch {
            title: Some("ship it".into()),
            ..TaskPatch::default()
        };
        host.inner
            .job(id)
            .unwrap()
            .submit(Author::Human, Event::TaskSet { task, patch })
            .unwrap();
        let second = call(&host, &Caller::Local, "job", &ask).unwrap();
        assert_ne!(text(&first, &["cursor"]), text(&second, &["cursor"]));
        let Json::Arr(plan) = get(get(&second, "detail"), "plan") else {
            panic!()
        };
        assert_eq!(plan.len(), 1);
        assert_eq!(text(&plan[0], &["title"]), "ship it");
        assert_eq!(text(&plan[0], &["source"]), "human");
        assert_eq!(text(&plan[0], &["status", "kind"]), "Pending");
        assert_eq!(text(&plan[0], &["key"]), task.0.to_string());

        let tree = head_after_edit(&host, &root, &job);
        let third = call(&host, &Caller::Local, "job", &ask).unwrap();
        let head = get(get(&third, "detail"), "head");
        assert_eq!(text(head, &["tree"]), tree);
        assert_eq!(
            get(head, "seq"),
            &Json::Num(argus_json::Number::from_u64(1))
        );

        let missing = r#"{"job":"0f8fad5d-d9cb-469f-a165-70867728950e"}"#;
        assert!(matches!(
            call(&host, &Caller::Local, "job", missing),
            Err(ApiError::NotFound { .. })
        ));
        host.shutdown();
    }

    #[test]
    fn tasks_are_created_once_per_title_and_agents_edit_only_their_own() {
        let (host, _root, repo) = host();
        let job = start(&host, &repo, "req-tasks");
        let plan = |host: &Host| {
            let v = call(
                host,
                &Caller::Local,
                "job",
                &format!(r#"{{"job":"{job}"}}"#),
            )
            .unwrap();
            let Json::Arr(rows) = get(get(&v, "detail"), "plan").clone() else {
                panic!()
            };
            rows
        };
        let add = format!(r#"{{"job":"{job}","title":"ship it"}}"#);
        let saved = call(&host, &Caller::Local, "set_task", &add).unwrap();
        let task = text(&saved, &["task"]).to_owned();
        let again = call(&host, &Caller::Local, "set_task", &add).unwrap();
        assert_eq!(
            text(&again, &["task"]),
            task,
            "a retried add makes no second task"
        );
        assert_eq!(plan(&host).len(), 1);

        let done = format!(
            r#"{{"job":"{job}","task":"{task}","status":{{"kind":"Done","result":"shipped"}}}}"#
        );
        call(&host, &Caller::Local, "set_task", &done).unwrap();
        let rows = plan(&host);
        assert_eq!(text(&rows[0], &["status", "kind"]), "Done");
        assert_eq!(text(&rows[0], &["status", "result"]), "shipped");
        assert_eq!(
            text(&rows[0], &["title"]),
            "ship it",
            "a patch keeps what it omits"
        );

        let id = argus_core::ids::Id128::parse(&job).unwrap();
        let run = argus_core::ids::Id128::derive("agent", &id.0.to_le_bytes()).to_string();
        let agent = Caller::Agent { run: run.clone() };
        let step = format!(r#"{{"job":"{job}","parent":"{task}","title":"step","weight":2}}"#);
        let saved = call(&host, &agent, "set_task", &step).unwrap();
        let sub = text(&saved, &["task"]).to_owned();
        assert_ne!(sub, task);
        let rows = plan(&host);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(text(&rows[1], &["key"]), sub);
        assert_eq!(text(&rows[1], &["source"]), run);
        assert_eq!(
            rows[1].get("depth"),
            Some(&Json::Num(argus_json::Number::from_u64(1)))
        );

        let mine = format!(r#"{{"job":"{job}","task":"{sub}","status":{{"kind":"InProgress"}}}}"#);
        call(&host, &agent, "set_task", &mine).unwrap();
        assert!(matches!(
            call(&host, &agent, "set_task", &done),
            Err(ApiError::Forbidden { .. })
        ));

        for bad in [
            format!(r#"{{"job":"{job}"}}"#),
            format!(r#"{{"job":"{job}","title":"x","weight":0}}"#),
            format!(r#"{{"job":"{job}","task":"nope","title":"x"}}"#),
        ] {
            assert!(
                matches!(
                    call(&host, &Caller::Local, "set_task", &bad),
                    Err(ApiError::BadInput { .. })
                ),
                "{bad}"
            );
        }
        host.shutdown();
    }

    #[test]
    fn a_bookmark_marks_a_fact_once_and_shows_on_the_timeline() {
        let (host, _root, repo) = host();
        let job = start(&host, &repo, "req-bookmark");
        let ask =
            format!(r#"{{"job":"{job}","from_ms":0,"to_ms":9007199254740991,"bucket":"H1"}}"#);
        let page = call(&host, &Caller::Local, "timeline", &ask).unwrap();
        let Json::Arr(items) = get(&page, "items") else {
            panic!()
        };
        let fact = text(&items[0], &["fact"]).to_owned();
        let mark = format!(
            r#"{{"request_id":"bm-1","job":"{job}","fact":"{fact}","kind":"Pitfall","note":"slow start\nmore"}}"#
        );
        let ack = call(&host, &Caller::Local, "bookmark", &mark).unwrap();
        assert_eq!(get(&ack, "duplicate"), &Json::Bool(false));
        let ack = call(&host, &Caller::Local, "bookmark", &mark).unwrap();
        assert_eq!(get(&ack, "duplicate"), &Json::Bool(true));

        let page = call(&host, &Caller::Local, "timeline", &ask).unwrap();
        let Json::Arr(items) = get(&page, "items") else {
            panic!()
        };
        let titles: Vec<&str> = items.iter().map(|i| text(i, &["title"])).collect();
        assert_eq!(
            titles
                .iter()
                .filter(|t| **t == "Pitfall: slow start")
                .count(),
            1,
            "{titles:?}"
        );

        let bad = format!(
            r#"{{"request_id":"bm-2","job":"{job}","fact":"nope","kind":"Idea","note":""}}"#
        );
        assert!(matches!(
            call(&host, &Caller::Local, "bookmark", &bad),
            Err(ApiError::BadInput { .. })
        ));
        host.shutdown();
    }

    /// Polls `done` every 20 ms for up to 10 s.
    fn eventually(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = crate::clock::monotonic() + std::time::Duration::from_secs(10);
        while !done() {
            assert!(crate::clock::monotonic() < deadline, "{what}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    fn candidates(host: &Host) -> Vec<(String, String)> {
        let list = call(host, &Caller::Local, "candidates", "{}").unwrap();
        let Json::Arr(items) = get(&list, "candidates") else {
            panic!()
        };
        items
            .iter()
            .map(|c| (text(c, &["id"]).to_owned(), text(c, &["name"]).to_owned()))
            .collect()
    }

    #[test]
    fn an_insight_run_proposes_skills_that_are_then_written_or_dismissed() {
        use argus_core::event::RunPurpose;
        use argus_core::ids::{Attempt, Id128, RunId};
        use argus_core::source::{SourceKind, SourceMeta, SourceOrigin};
        let (host, root, repo) = host();
        let job = start(&host, &repo, "req-insight");
        let job_id = Id128::parse(&job).unwrap();
        let agent = Id128::derive("agent", &job_id.0.to_le_bytes());
        let typed = format!(
            r#"{{"request_id":"in-1","job":"{job}","run":"{agent}","text":"run fmt first"}}"#
        );
        call(&host, &Caller::Local, "send_input", &typed).unwrap();
        let ask = r#"{"request_id":"ins-1","period":"last-24h","model":{"agent":"Claude","model":"haiku","effort":null}}"#;
        let got = call(&host, &Caller::Local, "request_insights", ask).unwrap();
        assert_eq!(text(&got, &["job"]), "", "the meta ledger is no job");
        let again = call(&host, &Caller::Local, "request_insights", ask).unwrap();
        assert_eq!(text(&again, &["run"]), text(&got, &["run"]));
        let run = RunId(Id128::parse(text(&got, &["run"])).unwrap());
        let meta = host.inner.meta().unwrap();
        let prompt = meta.read(&mut Vec::new(), move |l| {
            match &l.views().runs().get(&run).unwrap().purpose {
                RunPurpose::Insight { llm, .. } => llm.prompt.clone(),
                other => panic!("{other:?}"),
            }
        });
        assert!(prompt.contains(r#""fix the gate":"#), "{prompt}");
        assert!(prompt.contains("human typed: run fmt first"), "{prompt}");

        // The model's answer, as it arrives on the run's stdout.
        let answer = "```json\n[{\"name\":\"run-fmt-first\",\"description\":\"Use before tests.\",\"why\":\"w\",\"body\":\"b\",\"evidence\":[]},{\"name\":\"read-errors\",\"description\":\"d\",\"why\":\"w\",\"body\":\"b\",\"evidence\":[]}]\n```";
        let line = Json::Obj(vec![
            ("type".into(), Json::str("result")),
            ("result".into(), Json::str(answer)),
            ("is_error".into(), Json::Bool(false)),
        ]);
        let origin = SourceOrigin::Stdout;
        let source = SourceMeta {
            id: SourceMeta::derive_id(run, Attempt(0), &origin),
            run,
            attempt: Attempt(0),
            kind: SourceKind::ClaudeStreamJson,
            origin,
        };
        let bytes = format!("{}\n", argus_json::write(&line)).into_bytes();
        crate::ledger_thread::record(&meta.sender(), source, bytes).unwrap();
        let proposed = candidates(&host);
        let names: Vec<&str> = proposed.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(names, ["run-fmt-first", "read-errors"]);
        let (first, second) = (&proposed[0].0, &proposed[1].0);

        let target = root.join("skills");
        let accept = |request: &str, candidate: &str, name: &str, target: &str| {
            let input = format!(
                r#"{{"request_id":"{request}","candidate":"{candidate}","name":"{name}","body":"Run fmt.","target":"{target}"}}"#
            );
            call(&host, &Caller::Local, "accept_candidate", &input)
        };
        let dir = target.display().to_string();
        assert!(matches!(
            accept("acc-0", first, "Not A Name", &dir),
            Err(ApiError::BadInput { .. })
        ));
        assert!(matches!(
            accept("acc-0", first, "run-fmt-first", "relative/skills"),
            Err(ApiError::BadInput { .. })
        ));
        assert!(matches!(
            accept("acc-0", "host:1.0#0", "run-fmt-first", &dir),
            Err(ApiError::NotFound { .. })
        ));
        let written = accept("acc-1", first, "run-fmt-first", &dir).unwrap();
        assert_eq!(text(&written, &["job"]), "");
        let skill = target.join("run-fmt-first").join("SKILL.md");
        eventually("the skill is written", || skill.exists());
        let text_of = std::fs::read_to_string(&skill).unwrap();
        assert!(text_of.ends_with("\n---\n\nRun fmt."), "{text_of}");

        let dismiss = format!(r#"{{"candidate":"{second}"}}"#);
        call(&host, &Caller::Local, "dismiss_candidate", &dismiss).unwrap();
        assert_eq!(candidates(&host), []);
        assert!(matches!(
            accept("acc-2", second, "read-errors", &dir),
            Err(ApiError::Rejected { .. })
        ));
        host.shutdown();
    }

    /// The job loop starts a run after the batch that requested it: waits for that.
    fn wait_started(host: &Host, job: &str, run: argus_core::ids::RunId) {
        until(host, job, move |l| {
            l.views()
                .runs()
                .get(&run)
                .is_some_and(|r| !r.attempts.is_empty())
        });
    }

    #[test]
    fn a_hook_payload_is_kept_verbatim_in_its_runs_hook_log() {
        use argus_core::ids::{Attempt, Id128, RunId};
        use argus_core::source::{SourceMeta, SourceOrigin};
        let (host, _root, repo) = host();
        let job = start(&host, &repo, "req-hook");
        let id = Id128::parse(&job).unwrap();
        let run = RunId(Id128::derive("agent", &id.0.to_le_bytes()));
        let agent = Caller::Agent {
            run: run.0.to_string(),
        };
        // A hook comes from a running agent; the run starts after the batch that asked.
        wait_started(&host, &job, run);
        let bodies = [
            r#"{"hook_event_name":"Notification","message":"Claude needs your permission to use Bash"}"#,
            r#"{"hook_event_name":"Stop"}"#,
        ];
        for body in bodies {
            let input = Json::Obj(vec![("body".into(), Json::str(body))]);
            host.call(&agent, "hook", &input).unwrap();
        }
        let source = SourceMeta::derive_id(run, Attempt(0), &SourceOrigin::Hook);
        let ask = format!(r#"{{"job":"{job}","source":"{}","limit":10}}"#, source.0);
        let page = call(&host, &Caller::Local, "raw", &ask).unwrap();
        assert_eq!(records(&page), bodies);

        let input = Json::Obj(vec![("body".into(), Json::str(bodies[1]))]);
        assert!(matches!(
            host.call(&Caller::Local, "hook", &input),
            Err(ApiError::Forbidden { .. })
        ));
        let stranger = Caller::Agent {
            run: Id128(7).to_string(),
        };
        assert!(matches!(
            host.call(&stranger, "hook", &input),
            Err(ApiError::NotFound { .. })
        ));
        host.shutdown();
    }

    #[test]
    fn the_presets_list_their_models_and_the_default() {
        let (host, _root, _repo) = host();
        let presets = call(&host, &Caller::Local, "presets", "{}").unwrap();
        assert_eq!(text(&presets, &["default"]), "default");
        let Json::Arr(list) = get(&presets, "presets") else {
            panic!()
        };
        assert_eq!(list.len(), 1);
        assert_eq!(text(&list[0], &["name"]), "default");
        let Json::Arr(models) = get(&list[0], "models") else {
            panic!()
        };
        assert_eq!(text(&models[0], &["agent"]), "Claude");
        assert_eq!(text(&models[0], &["model"]), "opus");
        host.shutdown();
    }

    #[test]
    fn a_review_request_asks_each_model_once_about_the_head() {
        let (host, root, repo) = host();
        let job = start(&host, &repo, "req-review-runs");
        let ask = |reviewers: &str, request: &str| {
            format!(
                r#"{{"request_id":"{request}","job":"{job}","reviewers":{reviewers},"lens":"Security","focus":"the parser"}}"#
            )
        };
        let default = ask(r#"{"kind":"Default"}"#, "rv-1");
        assert!(
            matches!(
                call(&host, &Caller::Local, "request_review", &default),
                Err(ApiError::NotFound { .. })
            ),
            "nothing to review before the first snapshot"
        );

        let tree = head_after_edit(&host, &root, &job);
        let runs = |v: &Json| -> Vec<String> {
            let Json::Arr(runs) = get(v, "runs") else {
                panic!()
            };
            runs.iter().map(|r| text(r, &["run"]).to_owned()).collect()
        };
        let first = runs(&call(&host, &Caller::Local, "request_review", &default).unwrap());
        assert_eq!(first.len(), 1);
        let again = runs(&call(&host, &Caller::Local, "request_review", &default).unwrap());
        assert_eq!(again, first, "a retried request asks no one new");

        let two = ask(
            r#"{"kind":"Models","models":[{"agent":"Codex","model":"gpt-5","effort":"High"},{"agent":"Claude","model":"sonnet","effort":null}]}"#,
            "rv-2",
        );
        let panel = runs(&call(&host, &Caller::Local, "request_review", &two).unwrap());
        assert_eq!(panel.len(), 2);
        assert!(panel.iter().all(|r| !first.contains(r)));

        let screen = call(
            &host,
            &Caller::Local,
            "review",
            &format!(r#"{{"job":"{job}"}}"#),
        )
        .unwrap();
        let Json::Arr(cards) = get(&screen, "reviews") else {
            panic!()
        };
        let mut shown: Vec<&str> = cards.iter().map(|c| text(c, &["run"])).collect();
        shown.sort();
        let mut asked: Vec<&str> = first.iter().chain(&panel).map(String::as_str).collect();
        asked.sort();
        assert_eq!(shown, asked);
        assert!(cards.iter().all(|c| text(c, &["tree"]) == tree));
        assert!(cards.iter().all(|c| text(c, &["lens"]) == "Security"));

        for bad in [
            ask(r#"{"kind":"Preset","name":"nope"}"#, "rv-3"),
            ask(r#"{"kind":"Preset","name":"Not Kebab"}"#, "rv-4"),
            ask(r#"{"kind":"Models","models":[]}"#, "rv-5"),
            ask(
                r#"{"kind":"Models","models":[{"agent":"Claude","model":"--help","effort":null}]}"#,
                "rv-6",
            ),
        ] {
            assert!(
                matches!(
                    call(&host, &Caller::Local, "request_review", &bad),
                    Err(ApiError::BadInput { .. })
                ),
                "{bad}"
            );
        }
        host.shutdown();
    }

    #[test]
    fn a_check_request_runs_once_on_the_head_and_shows_on_the_review_screen() {
        let (host, root, repo) = host();
        let job = start(&host, &repo, "req-check");
        let ask = |check: &str, request: &str| {
            format!(r#"{{"request_id":"{request}","job":"{job}","check":{check}}}"#)
        };
        let tla = ask(
            r#"{"kind":"Tla","spec":"specs/Job.tla","config":"specs/Job.cfg","engine":"Tlars","workers":4}"#,
            "ck-1",
        );
        assert!(matches!(
            call(&host, &Caller::Local, "request_check", &tla),
            Err(ApiError::NotFound { .. })
        ));

        let tree = head_after_edit(&host, &root, &job);
        let first = call(&host, &Caller::Local, "request_check", &tla).unwrap();
        assert_eq!(text(&first, &["job"]), job);
        let again = call(&host, &Caller::Local, "request_check", &tla).unwrap();
        assert_eq!(text(&again, &["run"]), text(&first, &["run"]));
        let lean = ask(r#"{"kind":"Lean","root":"proofs","files":[]}"#, "ck-2");
        let second = call(&host, &Caller::Local, "request_check", &lean).unwrap();

        let screen = call(
            &host,
            &Caller::Local,
            "review",
            &format!(r#"{{"job":"{job}"}}"#),
        )
        .unwrap();
        let Json::Arr(cards) = get(&screen, "checks") else {
            panic!()
        };
        let mut shown: Vec<(&str, &str)> = cards
            .iter()
            .map(|c| (text(c, &["run"]), text(c, &["target", "kind"])))
            .collect();
        shown.sort();
        let mut asked = vec![
            (text(&first, &["run"]), "Tla"),
            (text(&second, &["run"]), "Lean"),
        ];
        asked.sort();
        assert_eq!(shown, asked);
        assert!(cards.iter().all(|c| text(c, &["tree"]) == tree));
        let tla_card = cards
            .iter()
            .find(|c| text(c, &["target", "kind"]) == "Tla")
            .unwrap();
        assert_eq!(text(tla_card, &["target", "config"]), "specs/Job.cfg");
        assert_eq!(text(tla_card, &["engine"]), "Tlars");

        let device = ask(
            r#"{"kind":"Device","project":"app","platform":"Ios","app":{"kind":"ExpoGo","sdk":null},"driver":{"kind":"Script","path":"e2e.sh"},"max_minutes":10}"#,
            "ck-3",
        );
        assert!(matches!(
            call(&host, &Caller::Local, "request_check", &device),
            Err(ApiError::Rejected { .. })
        ));
        let outside = ask(
            r#"{"kind":"Tla","spec":"../Job.tla","config":null,"engine":"JavaTlc","workers":null}"#,
            "ck-4",
        );
        assert!(matches!(
            call(&host, &Caller::Local, "request_check", &outside),
            Err(ApiError::BadInput { .. })
        ));
        host.shutdown();
    }

    #[test]
    fn stats_count_what_happened_in_a_period_by_group() {
        let (host, _root, repo) = host();
        let job = start(&host, &repo, "req-stats");
        let id = argus_core::ids::Id128::parse(&job).unwrap();
        let run = argus_core::ids::Id128::derive("agent", &id.0.to_le_bytes()).to_string();
        for n in 0..2 {
            let typed =
                format!(r#"{{"request_id":"in-{n}","job":"{job}","run":"{run}","text":"y\r"}}"#);
            call(&host, &Caller::Local, "send_input", &typed).unwrap();
        }
        let ask = |period: &str, by: &str| format!(r#"{{"period":"{period}","group_by":"{by}"}}"#);
        let table = call(&host, &Caller::Local, "stats", &ask("today", "Agent")).unwrap();
        assert_eq!(
            get(&table, "exact"),
            &Json::Bool(true),
            "whole days are whole hours"
        );
        let Json::Arr(rows) = get(&table, "rows") else {
            panic!()
        };
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(text(&rows[0], &["key"]), "codex");
        assert_eq!(text(&rows[0], &["human_inputs"]), "2");
        assert_eq!(text(&rows[0], &["prompts"]), "0");
        assert_eq!(
            get(&rows[0], "runs"),
            &Json::Num(argus_json::Number::from_u64(1))
        );

        let table = call(&host, &Caller::Local, "stats", &ask("last-24h", "Job")).unwrap();
        assert_eq!(get(&table, "exact"), &Json::Bool(false));
        let Json::Arr(rows) = get(&table, "rows") else {
            panic!()
        };
        let from = get(&table, "period_from_ms");
        let to = get(&table, "period_to_ms");
        let ms = |v: &Json| match v {
            Json::Num(n) => n.as_i64().unwrap(),
            _ => panic!("{v:?}"),
        };
        assert_eq!(ms(to) - ms(from), 24 * 3_600_000);
        assert!(rows.iter().all(|r| text(r, &["key"]) == job), "{rows:?}");

        let table = call(&host, &Caller::Local, "stats", &ask("2001-01", "Agent")).unwrap();
        assert_eq!(get(&table, "rows"), &Json::Arr(vec![]));
        assert!(matches!(
            call(&host, &Caller::Local, "stats", &ask("someday", "Agent")),
            Err(ApiError::BadInput { .. })
        ));
        host.shutdown();
    }

    /// Blocks until `pred` holds for the job's ledger. It is checked now and again after
    /// each push of the job's `job` subscription, whose cursor moves whenever a view it
    /// reads changes, so this waits on the job loop's events, not on time. It fails when
    /// nothing changes for 10 s.
    fn until<P>(host: &Host, job: &str, pred: P)
    where
        P: Fn(&argus_core::JobLedger) -> bool + Clone + Send + 'static,
    {
        use argus_core::ids::{Id128, JobId};
        let handle = host.inner.job(JobId(Id128::parse(job).unwrap())).unwrap();
        let (tx, changed) = std::sync::mpsc::channel();
        let into: Box<dyn FnMut(Json) + Send> = Box::new(move |_| tx.send(()).unwrap_or(()));
        let input = parse(format!(r#"{{"job":"{job}"}}"#).as_bytes()).unwrap();
        let sub = host.subscribe(&Caller::Local, "job", input, into).unwrap();
        loop {
            let pred = pred.clone();
            if handle.read(&mut Vec::new(), move |l| pred(l)) {
                break;
            }
            changed
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("the job stopped changing before the condition held");
        }
        host.unsubscribe(sub);
    }

    /// The job's agent run has an attempt, so hooks and the timeline can name it. The
    /// loop starts a run in the batch after the one that requested it.
    fn agent_started(host: &Host, job: &str) {
        until(host, job, |l| {
            l.views().runs().iter().any(|(_, r)| !r.attempts.is_empty())
        });
    }

    /// What a test subscription received; `arrived` is notified on each push.
    #[derive(Default)]
    struct PushLog {
        values: std::sync::Mutex<Vec<Json>>,
        arrived: std::sync::Condvar,
    }

    type Pushes = std::sync::Arc<PushLog>;

    fn sink() -> (Pushes, Box<dyn FnMut(Json) + Send>) {
        let pushes = Pushes::default();
        let into = pushes.clone();
        let push = move |v| {
            into.values.lock().unwrap().push(v);
            into.arrived.notify_all();
        };
        (pushes, Box::new(push))
    }

    /// Waits on each push, up to 5 s, for one that satisfies `pred`.
    fn pushed(pushes: &Pushes, pred: impl Fn(&Json) -> bool) -> bool {
        let values = pushes.values.lock().unwrap();
        let wait = std::time::Duration::from_secs(5);
        let (values, _) = pushes
            .arrived
            .wait_timeout_while(values, wait, |v| !v.iter().any(&pred))
            .unwrap();
        values.iter().any(&pred)
    }

    #[test]
    fn a_subscription_pushes_its_value_now_and_again_only_when_it_changes() {
        let (host, _root, repo) = host();
        let (overview, into) = sink();
        let input = parse(b"{}").unwrap();
        host.subscribe(&Caller::Local, "overview", input, into)
            .unwrap();
        {
            let first = overview.values.lock().unwrap();
            assert_eq!(
                first.len(),
                1,
                "the current value is pushed before subscribe returns"
            );
            assert_eq!(get(&first[0], "jobs"), &Json::Arr(vec![]));
        }
        let job = start(&host, &repo, "req-sub");
        assert!(pushed(
            &overview,
            |v| matches!(get(v, "jobs"), Json::Arr(j) if j.len() == 1)
        ));

        let (detail, into) = sink();
        let input = parse(format!(r#"{{"job":"{job}"}}"#).as_bytes()).unwrap();
        let sub = host.subscribe(&Caller::Local, "job", input, into).unwrap();
        let add = format!(r#"{{"job":"{job}","title":"ship it"}}"#);
        call(&host, &Caller::Local, "set_task", &add).unwrap();
        let has_task = |v: &Json| argus_json::write(v).contains("ship it");
        assert!(pushed(&detail, has_task));
        // Let the job settle, then check no push repeated the one before it.
        std::thread::sleep(std::time::Duration::from_millis(400));
        {
            let all = detail.values.lock().unwrap();
            assert!(all.windows(2).all(|w| w[0] != w[1]), "{} pushes", all.len());
        }

        host.unsubscribe(sub);
        let seen = detail.values.lock().unwrap().len();
        let more = format!(r#"{{"job":"{job}","title":"and test it"}}"#);
        call(&host, &Caller::Local, "set_task", &more).unwrap();
        assert!(pushed(&overview, |v| argus_json::write(v).contains(&job)));
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert_eq!(
            detail.values.lock().unwrap().len(),
            seen,
            "nothing after unsubscribe"
        );

        let (_, into) = sink();
        assert!(matches!(
            host.subscribe(&Caller::Local, "presets", parse(b"{}").unwrap(), into),
            Err(ApiError::BadInput { .. })
        ));
        let (_, into) = sink();
        assert!(matches!(
            host.subscribe(&Caller::Local, "nope", parse(b"{}").unwrap(), into),
            Err(ApiError::UnknownOp { .. })
        ));
        host.shutdown();
    }

    #[test]
    fn an_import_makes_one_job_of_a_transcript_and_reads_it() {
        let (host, root, repo) = host();
        let file = root.join("old-session.jsonl");
        let line = r#"{"type":"user","uuid":"u1","parentUuid":null,"timestamp":"2025-06-01T10:00:00.000Z","isSidechain":false,"message":{"role":"user","content":"add retries"}}"#;
        std::fs::write(&file, format!("{line}\n")).unwrap();
        let input = format!(
            r#"{{"transcript":"{}","agent":"Claude","repo":"{}","title":null}}"#,
            file.display(),
            repo.display()
        );
        let first = call(&host, &Caller::Local, "import", &input).unwrap();
        // The same file again is the same job and run: nothing is read twice.
        assert_eq!(
            call(&host, &Caller::Local, "import", &input).unwrap(),
            first
        );
        let job = text(&first, &["job"]).to_owned();

        let overview = call(&host, &Caller::Local, "overview", "{}").unwrap();
        let Some(Json::Arr(cards)) = overview.get("jobs") else {
            panic!("{}", argus_json::write(&overview))
        };
        assert_eq!(cards.len(), 1);
        assert_eq!(text(&cards[0], &["title"]), "old-session");
        let ask =
            format!(r#"{{"job":"{job}","from_ms":0,"to_ms":9007199254740991,"bucket":null}}"#);
        eventually("the transcript's prompt is on the timeline", || {
            let page = call(&host, &Caller::Local, "timeline", &ask).unwrap();
            let Json::Arr(items) = get(&page, "items") else {
                panic!()
            };
            items.iter().any(|i| text(i, &["kind"]) == "Prompt")
        });

        // A file that is not there makes no job.
        let missing = input.replace("old-session", "no-such-session");
        let err = call(&host, &Caller::Local, "import", &missing).unwrap_err();
        assert!(
            matches!(&err, ApiError::BadInput { path, .. } if path == "transcript"),
            "{err:?}"
        );
        host.shutdown();
    }

    #[test]
    fn the_timeline_lists_what_happened_and_its_quarters() {
        let (host, _root, repo) = host();
        let job = start(&host, &repo, "req-timeline");
        let ask =
            format!(r#"{{"job":"{job}","from_ms":0,"to_ms":9007199254740991,"bucket":"M15"}}"#);
        agent_started(&host, &job);
        let page = call(&host, &Caller::Local, "timeline", &ask).unwrap();
        let Json::Arr(items) = get(&page, "items") else {
            panic!()
        };
        let titles: Vec<&str> = items.iter().map(|i| text(i, &["title"])).collect();
        assert!(titles.contains(&"requested agent"), "{titles:?}");
        assert!(titles.contains(&"attempt 0 started"), "{titles:?}");
        let lanes: Vec<&str> = items.iter().map(|i| text(i, &["lane", "kind"])).collect();
        assert!(
            lanes.iter().all(|l| *l == "Agent" || *l == "Host"),
            "{lanes:?}"
        );
        assert!(
            items
                .iter()
                .all(|i| argus_core::ids::FactId::parse(text(i, &["fact"])).is_some())
        );
        let Json::Arr(buckets) = get(&page, "buckets") else {
            panic!()
        };
        assert!(!buckets.is_empty());
        assert_eq!(text(&buckets[0], &["width"]), "M15");

        let no_buckets = format!(r#"{{"job":"{job}","from_ms":0,"to_ms":1,"bucket":null}}"#);
        let empty = call(&host, &Caller::Local, "timeline", &no_buckets).unwrap();
        assert_eq!(get(&empty, "items"), &Json::Arr(vec![]));
        assert_eq!(get(&empty, "buckets"), &Json::Arr(vec![]));
        host.shutdown();
    }

    /// Records `lines` as a plain-text source of the job's agent run; returns its id.
    fn feed_source(host: &Host, job: &str, lines: &[&str]) -> String {
        feed_kind(host, job, SourceKind::PlainText, lines)
    }

    /// Records `lines` as a source of `kind` of the job's agent run; returns its id.
    fn feed_kind(host: &Host, job: &str, kind: SourceKind, lines: &[&str]) -> String {
        use argus_core::ids::{Attempt, Id128, JobId, RunId};
        use argus_core::source::{RawFrame, SourceMeta, SourceOrigin};
        let id = JobId(Id128::parse(job).unwrap());
        let handle = host.inner.job(id).unwrap();
        let run = RunId(Id128::derive("agent", &id.0.0.to_le_bytes()));
        // A file the agent's run never writes itself: its stdin source holds the prompt.
        let origin = SourceOrigin::File("fed.txt".into());
        let meta = SourceMeta {
            id: SourceMeta::derive_id(run, Attempt(0), &origin),
            run,
            attempt: Attempt(0),
            kind,
            origin,
        };
        let source = meta.id;
        crate::ledger_thread::open_source(&handle.sender(), meta).unwrap();
        let mut offset = 0;
        let frames = lines
            .iter()
            .map(|l| {
                let frame = RawFrame::Bytes {
                    offset,
                    bytes: l.as_bytes().to_vec(),
                };
                offset += l.len() as u64;
                frame
            })
            .collect();
        crate::ledger_thread::observe(&handle.sender(), source, frames);
        source.0.to_string()
    }

    #[test]
    fn the_conversation_shows_every_word_with_each_call_beside_its_result() {
        let (host, _root, repo) = host();
        let job = start(&host, &repo, "req-conv");
        let long = "x".repeat(CLIP_CHARS + 5);
        let lines = [
            r#"{"type":"user","uuid":"u1","timestamp":"2026-12-01T00:00:01.000Z","message":{"role":"user","content":"fix it"}}"#.to_owned() + "\n",
            r#"{"type":"assistant","uuid":"a1","parentUuid":"u1","timestamp":"2026-12-01T00:00:02.000Z","message":{"id":"m1","model":"opus","content":[{"type":"thinking","thinking":"look first"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#.to_owned() + "\n",
            format!(r#"{{"type":"user","uuid":"u2","parentUuid":"a1","timestamp":"2026-12-01T00:00:03.000Z","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t1","content":"{long}"}}]}}}}"#) + "\n",
            r#"{"type":"assistant","uuid":"a2","parentUuid":"u2","timestamp":"2026-12-01T00:00:04.000Z","message":{"id":"m2","model":"opus","content":[{"type":"text","text":"done\nall of it"}],"stop_reason":"end_turn"}}"#.to_owned() + "\n",
        ];
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        feed_kind(&host, &job, SourceKind::ClaudeTranscript, &lines);
        let ask = |before: Option<&str>, limit: u16| {
            let before = before.map_or("null".to_owned(), |b| format!("\"{b}\""));
            let input =
                format!(r#"{{"job":"{job}","from":null,"before":{before},"limit":{limit}}}"#);
            call(&host, &Caller::Local, "conversation", &input).unwrap()
        };
        let entries = |page: &Json| match get(page, "entries") {
            Json::Arr(e) => e.clone(),
            other => panic!("{}", argus_json::write(other)),
        };
        until(&host, &job, |l| l.views().conversation().len() == 5);
        let page = ask(None, 50);
        let all = entries(&page);
        let kinds: Vec<&str> = all.iter().map(|e| text(e, &["said", "kind"])).collect();
        assert_eq!(
            kinds,
            ["Prompt", "Thinking", "ToolCall", "Reply", "TurnEnded"]
        );
        assert_eq!(text(&all[0], &["said", "text", "text"]), "fix it");
        assert_eq!(text(&all[1], &["said", "text", "text"]), "look first");
        let tool = get(&all[2], "said");
        assert_eq!(text(tool, &["name"]), "Bash");
        assert_eq!(text(tool, &["input", "text"]), r#"{"command":"ls"}"#);
        assert_eq!(text(tool, &["state", "kind"]), "Done");
        let result = get(get(tool, "state"), "output");
        assert_eq!(get(result, "ok"), &Json::Bool(true));
        assert_eq!(text(result, &["output", "text"]), &long[..CLIP_CHARS]);
        assert_eq!(
            get(get(result, "output"), "more"),
            &Json::Num(argus_json::Number::from_u64(5))
        );
        assert_eq!(
            text(&all[3], &["said", "text", "text"]),
            "done\nall of it",
            "never cut to a line"
        );
        assert_eq!(text(&all[3], &["said", "model"]), "opus");
        assert_eq!(get(&page, "earlier"), &Json::Bool(false));
        assert_eq!(
            get(&page, "total"),
            &Json::Num(argus_json::Number::from_u64(5))
        );

        // Paging back from the reply gives what came before it.
        let newest = ask(None, 2);
        assert_eq!(get(&newest, "earlier"), &Json::Bool(true));
        let first = entries(&newest)[0].clone();
        assert_eq!(text(&first, &["said", "kind"]), "Reply");
        let older = ask(Some(text(&first, &["cursor"])), 50);
        let older = entries(&older);
        let kinds: Vec<&str> = older.iter().map(|e| text(e, &["said", "kind"])).collect();
        assert_eq!(kinds, ["Prompt", "Thinking", "ToolCall"]);
        // From an entry on: the oldest there, so pages that meet leave nothing out.
        let first_cursor = text(&all[0], &["cursor"]).to_owned();
        let input = format!(r#"{{"job":"{job}","from":"{first_cursor}","before":null,"limit":2}}"#);
        let from = call(&host, &Caller::Local, "conversation", &input).unwrap();
        let oldest = entries(&from);
        let kinds: Vec<&str> = oldest.iter().map(|e| text(e, &["said", "kind"])).collect();
        assert_eq!(kinds, ["Prompt", "Thinking"]);
        assert_eq!(get(&from, "later"), &Json::Bool(true));
        assert_eq!(get(&from, "earlier"), &Json::Bool(false));
        // A start after the end is an empty page, never a crash.
        let last_cursor = text(&all[4], &["cursor"]).to_owned();
        let input = format!(
            r#"{{"job":"{job}","from":"{last_cursor}","before":"{first_cursor}","limit":5}}"#
        );
        let reversed = call(&host, &Caller::Local, "conversation", &input).unwrap();
        assert!(entries(&reversed).is_empty());
        let bad = format!(r#"{{"job":"{job}","from":"nope","before":null,"limit":5}}"#);
        assert!(matches!(
            call(&host, &Caller::Local, "conversation", &bad),
            Err(ApiError::BadInput { path, .. }) if path == "from"
        ));
        let bad = format!(r#"{{"job":"{job}","from":null,"before":"nope","limit":5}}"#);
        assert!(matches!(
            call(&host, &Caller::Local, "conversation", &bad),
            Err(ApiError::BadInput { .. })
        ));
        host.shutdown();
    }

    fn records(page: &Json) -> Vec<&str> {
        let Json::Arr(records) = get(page, "records") else {
            panic!()
        };
        records.iter().map(|r| text(r, &["text"])).collect()
    }

    #[test]
    fn the_raw_log_pages_a_source_and_shows_an_authored_event_as_stored() {
        let (host, _root, repo) = host();
        let job = start(&host, &repo, "req-raw");
        let source = feed_source(
            &host,
            &job,
            &["line 0\n", "line 1\n", "line 2\n", "line 3\n", "line 4\n"],
        );
        let page = |around: Option<&str>, source: Option<&str>| {
            let quote = |v: Option<&str>| v.map_or("null".to_owned(), |s| format!("\"{s}\""));
            let ask = format!(
                r#"{{"job":"{job}","source":{},"around_fact":{},"limit":2}}"#,
                quote(source),
                quote(around)
            );
            call(&host, &Caller::Local, "raw", &ask)
        };
        // The source is fed through the loop; wait until all of it is stored.
        for _ in 0..200 {
            if records(&page(None, Some(&source)).unwrap()).len() == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let first = page(None, Some(&source)).unwrap();
        assert_eq!(records(&first), ["line 0\n", "line 1\n"]);
        let Json::Arr(rs) = get(&first, "records") else {
            panic!()
        };
        assert_eq!(text(&rs[0], &["format"]), "Text");
        assert_eq!(text(&rs[0], &["source"]), source);
        assert_eq!(get(&rs[0], "is_utf8"), &Json::Bool(true));
        assert_eq!(get(&rs[0], "repeat"), &Json::Bool(false));
        let next = text(&first, &["next"]).to_owned();
        let second = page(Some(&next), Some(&source)).unwrap();
        assert_eq!(records(&second), ["line 2\n", "line 3\n"]);
        // A fact of a source names its source.
        assert_eq!(
            records(&page(Some(&next), None).unwrap()),
            ["line 2\n", "line 3\n"]
        );
        let last = page(Some(text(&second, &["next"])), Some(&source)).unwrap();
        assert_eq!(records(&last), ["line 4\n"]);
        assert_eq!(get(&last, "next"), &Json::Null);

        let ask =
            format!(r#"{{"job":"{job}","from_ms":0,"to_ms":9007199254740991,"bucket":null}}"#);
        let timeline = call(&host, &Caller::Local, "timeline", &ask).unwrap();
        let Json::Arr(items) = get(&timeline, "items") else {
            panic!()
        };
        let opened = items
            .iter()
            .find(|i| text(i, &["lane", "kind"]) == "Host")
            .unwrap();
        let fact = text(opened, &["fact"]);
        let authored = page(Some(fact), None).unwrap();
        let Json::Arr(rs) = get(&authored, "records") else {
            panic!()
        };
        assert_eq!(rs.len(), 1);
        assert_eq!(text(&rs[0], &["format"]), "Event");
        assert_eq!(get(&rs[0], "source"), &Json::Null);
        assert_eq!(text(&rs[0], &["fact"]), fact);
        assert!(text(&rs[0], &["text"]).contains("fix the gate"));
        assert!(matches!(get(&rs[0], "reading"), Json::Obj(_)));
        assert_eq!(get(&authored, "next"), &Json::Null);

        assert!(matches!(page(None, None), Err(ApiError::BadInput { .. })));
        let unknown = Some("0f8fad5d-d9cb-469f-a165-70867728950e");
        assert!(matches!(
            page(None, unknown),
            Err(ApiError::NotFound { .. })
        ));
        host.shutdown();
    }

    #[test]
    fn the_review_screen_shows_the_head_hunks_their_threads_and_whether_it_can_merge() {
        let (host, root, repo) = host();
        let job = start(&host, &repo, "req-review");
        let ask = format!(r#"{{"job":"{job}"}}"#);
        let empty = call(&host, &Caller::Local, "review", &ask).unwrap();
        assert_eq!(get(&empty, "head"), &Json::Null);
        assert_eq!(get(&empty, "headline"), &Json::Null);
        assert_eq!(get(&empty, "agenda"), &Json::Arr(vec![]));
        assert_eq!(get(&empty, "can_merge"), &Json::Bool(false));

        let tree = head_after_edit(&host, &root, &job);
        let open = format!(
            r#"{{"request_id":"r-1","job":"{job}","anchor":{{"kind":"Code","tree":"{tree}","path":"a.txt","start":2,"end":2}},"body":"why two?"}}"#
        );
        call(&host, &Caller::Local, "open_thread", &open).unwrap();
        let screen = call(&host, &Caller::Local, "review", &ask).unwrap();
        assert_eq!(text(&screen, &["job"]), job);
        assert_eq!(text(&screen, &["base"]), git(&repo, &["rev-parse", "main"]));
        assert_eq!(text(&screen, &["head", "tree"]), tree);
        let num = |n: u64| Json::Num(argus_json::Number::from_u64(n));
        let headline = get(&screen, "headline");
        for (key, n) in [
            ("round", 1),
            ("files", 1),
            ("added", 1),
            ("removed", 0),
            ("unexplained", 1),
        ] {
            assert_eq!(get(headline, key), &num(n), "{key}");
        }
        assert_eq!(get(headline, "withheld"), &Json::Arr(vec![]));
        let Json::Arr(agenda) = get(&screen, "agenda") else {
            panic!()
        };
        assert_eq!(agenda.len(), 1);
        let item = &agenda[0];
        assert_eq!(text(item, &["hunk", "path"]), "a.txt");
        assert!(text(item, &["hunk", "text"]).contains("+two"));
        assert_eq!(get(get(item, "hunk"), "new_start"), &num(1));
        assert_eq!(get(get(item, "hunk"), "new_len"), &num(2));
        assert_eq!(text(item, &["provenance", "kind"]), "Unexplained");
        assert_eq!(text(item, &["tier"]), "Suspicious");
        let Json::Arr(threads) = get(item, "threads") else {
            panic!()
        };
        assert_eq!(threads.len(), 1);
        assert_eq!(text(&threads[0], &["at", "path"]), "a.txt");
        assert_eq!(get(get(&threads[0], "at"), "start"), &num(2));
        let Json::Arr(comments) = get(&threads[0], "comments") else {
            panic!()
        };
        assert_eq!(text(&comments[0], &["body"]), "why two?");
        assert_eq!(get(&comments[0], "draft"), &Json::Bool(true));
        assert_eq!(get(&screen, "drafts"), &num(1));
        assert_eq!(get(&screen, "threads"), &Json::Arr(vec![]));
        assert_eq!(get(&screen, "reviews"), &Json::Arr(vec![]));
        assert_eq!(get(&screen, "checks"), &Json::Arr(vec![]));
        assert_eq!(get(&screen, "can_merge"), &Json::Bool(false));

        let approve = format!(
            r#"{{"request_id":"r-2","job":"{job}","tree":"{tree}","verdict":"Approve","note":""}}"#
        );
        call(&host, &Caller::Local, "decide", &approve).unwrap();
        let approved = call(&host, &Caller::Local, "review", &ask).unwrap();
        assert_eq!(get(&approved, "can_merge"), &Json::Bool(true));
        assert_eq!(text(&approved, &["state", "kind"]), "Approved");
        host.shutdown();
    }
}
