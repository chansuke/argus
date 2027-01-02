import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import type { Attention, CallState, CheckCard, ConversationEntry, ConversationPage, ConversationQuery, PermissionWait, Said, Verdict } from "@argus/client";
import { App } from "../src/App";
import { href, type Route } from "../src/route";
import { ACK, fakeHost, overview, pulse, review, type FakeHost } from "./fake";

afterEach(cleanup);
// jsdom lays nothing out, so it has no scrolling to do.
Element.prototype.scrollIntoView = () => {};

function show(host: FakeHost, route: Route) {
  window.location.hash = href(route);
  render(<App api={host.api} />);
  return userEvent.setup();
}

const button = (name: string | RegExp) => screen.getByRole("button", { name });
const job = "j1";

describe("Glance", () => {
  it("shows the argus icon in the sidebar", () => {
    show(fakeHost(), { screen: "glance" });
    expect(screen.getByRole("img", { name: "argus" })).toBeTruthy();
  });

  it("keeps the host's order and opens the screen that answers each item", () => {
    const host = fakeHost();
    const item = (attention: Attention) => ({ job, title: "uploader retry", attention });
    host.push(
      "overview",
      overview({
        queue: [
          item({ kind: "AwaitingPermission", since_ms: 9, run: "r" }),
          item({ kind: "Counterexample", since_ms: 1 }),
          item({ kind: "AwaitingDecision", since_ms: 5 }),
        ],
      }),
    );
    show(host, { screen: "glance" });
    const queue = screen.getByRole("list", { name: /Needs you/ });
    const links = within(queue).getAllByRole("link");
    expect(links.map((l) => l.getAttribute("href"))).toEqual(["#/jobs/j1/job", "#/jobs/j1/checks", "#/jobs/j1/review"]);
  });
});

describe("Job", () => {
  const bash: PermissionWait = {
    kind: "Permission",
    tool: "Bash",
    input: '{"command":"git push --force"}',
    prompts: 1,
    can_allow: true,
  };
  const asking = (since_ms: number, wait = bash) =>
    pulse({
      attention: [{ kind: "AwaitingPermission", since_ms, run: "r" }],
      agents: [
        {
          run: "r",
          agent: "Claude",
          model: "opus",
          activity: { kind: "AwaitingHuman", since_ms, wait },
          calls_since_plan_change: 0,
        },
      ],
    });

  it("shows the call the prompt asks about, answers that prompt, and keeps typing away from it", async () => {
    const host = fakeHost();
    host.answer("answer_permission", ACK);
    host.push("job", asking(700));
    const user = show(host, { screen: "job", job });
    expect(screen.getByRole("heading", { name: /wants to use Bash/ })).toBeTruthy();
    expect(screen.getByLabelText("What it asks to do").textContent).toBe('{\n  "command": "git push --force"\n}');
    expect(screen.getByRole("textbox", { name: "Answer the permission prompt first" }).hasAttribute("disabled")).toBe(true);

    await user.click(button("Allow once"));
    expect(host.inputs("answer_permission")).toEqual([{ job, run: "r", since_ms: 700, answer: "Allow" }]);
    expect(screen.queryByRole("button", { name: "Allow once" })).toBeNull();

    // The next prompt is a new question.
    act(() => {
      host.push("job", asking(900));
    });
    await user.click(button("Deny"));
    expect(host.inputs("answer_permission").at(-1)).toEqual({ job, run: "r", since_ms: 900, answer: "Deny" });
  });

  it("does not say it sent an answer when the prompt already had one", async () => {
    const host = fakeHost();
    host.answer("answer_permission", () => ({ duplicate: true }));
    host.push("job", asking(700));
    const user = show(host, { screen: "job", job });
    await user.click(button("Allow once"));
    const status = await screen.findByRole("status");
    expect(status.textContent).toContain("already answered");
    expect(status.textContent).not.toContain("was sent");
  });

  it("offers no Allow where argus can't be sure, but always a way out", async () => {
    const host = fakeHost();
    host.answer("answer_permission", ACK);
    host.push("job", asking(700));
    const user = show(host, { screen: "job", job });
    expect(button("Allow once")).toBeTruthy();
    // A second prompt arrives: the first one may no longer be the one on screen.
    act(() => {
      host.push("job", asking(700, { ...bash, tool: null, input: null, prompts: 2, can_allow: false }));
    });
    expect(screen.queryByRole("button", { name: "Allow once" })).toBeNull();
    expect(screen.queryByLabelText("What it asks to do")).toBeNull();
    expect(screen.getByText(/2 prompts are waiting/)).toBeTruthy();
    await user.click(button("Deny"));
    expect(host.inputs("answer_permission")).toEqual([{ job, run: "r", since_ms: 700, answer: "Deny" }]);
  });

  it("lets the human say what to do after stopping the agent", () => {
    const host = fakeHost();
    const activity = { kind: "AwaitingHuman", since_ms: 1, wait: { kind: "Interrupted" } } as const;
    host.push("job", pulse({ agents: [{ run: "r", agent: "Claude", model: null, activity, calls_since_plan_change: 0 }] }));
    show(host, { screen: "job", job });
    expect(screen.getByText(/waiting for you/)).toBeTruthy();
    expect(screen.getByRole("textbox", { name: "Send to the terminal" }).hasAttribute("disabled")).toBe(false);
  });

  it("shows what the agent did last, one line each, and leads to the whole conversation", () => {
    const host = fakeHost();
    host.push("job", pulse({ agents: [agentRun] }));
    host.push("conversation", { entries: talk.slice(3), earlier: true, later: false, total: 7 });
    show(host, { screen: "job", job });
    expect(host.inputs("conversation")[0]).toEqual({ job, from: null, before: null, limit: 6 });
    const latest = screen.getByRole("region", { name: "Latest" });
    const lines = within(latest).getAllByRole("article").map((a) => a.querySelector(".line")?.textContent);
    expect(lines).toEqual([
      "cargo test",
      "Asked to use Bash: git push --force",
      "Interrupted in the middle of its turn",
      "I stopped.",
    ]);
    expect(within(latest).getByRole("link", { name: "The whole conversation →" }).getAttribute("href")).toBe("#/jobs/j1/conversation");
  });

  it("asks before it cancels a run", async () => {
    const host = fakeHost();
    const activity = { kind: "Thinking", since_ms: 1 } as const;
    host.push("job", pulse({ agents: [{ run: "r", agent: "Codex", model: null, activity, calls_since_plan_change: 0 }] }));
    const user = show(host, { screen: "job", job });
    await user.click(button("Cancel run"));
    expect(host.inputs("cancel_run")).toEqual([]);
    await user.click(button("Cancel this run"));
    expect(host.inputs("cancel_run")).toEqual([{ job, run: "r" }]);
  });

  it("offers a status only on the plan rows it can change", async () => {
    const host = fakeHost();
    const row = { depth: 0, status: { kind: "Pending" } as const, share: 0, source: "s", counted: true };
    host.push("job", pulse({}, { plan: [{ ...row, key: "k1", title: "mine" }, { ...row, key: null, title: "the agent's" }] }));
    const user = show(host, { screen: "job", job });
    expect(screen.queryByRole("combobox", { name: /the agent's/ })).toBeNull();
    await user.selectOptions(screen.getByRole("combobox", { name: "Status of mine" }), "Done");
    expect(host.inputs("set_task")).toEqual([
      { job, task: "k1", parent: null, title: null, weight: null, status: { kind: "Done", result: null } },
    ]);
  });
});

const clip = (text: string, more = 0) => ({ text, more });
const said = (n: number, s: Said, over: Partial<ConversationEntry> = {}): ConversationEntry => ({
  fact: `src-1:${String(n)}.0`,
  // Zero-padded, so cursors sort as the host's do.
  cursor: `${String(n).padStart(4, "0")}/src-1:${String(n)}.0`,
  run: "r",
  at_ms: n,
  sidechain: false,
  said: s,
  ...over,
});
const talk: ConversationEntry[] = [
  said(1, { kind: "Typed", by: "Host", text: clip("\x1b[B\r"), utf8: true }),
  said(2, { kind: "Prompt", text: clip("Fix the retry") }),
  said(3, { kind: "Thinking", text: clip("Look at the lease first") }),
  said(4, {
    kind: "ToolCall",
    call: "t1",
    name: "Bash",
    input: clip('{"command":"cargo test","description":"run tests"}'),
    state: { kind: "Done", output: { fact: "src-1:5.0", at_ms: 1404, ok: false, output: clip("test lease ... FAILED", 1200) } },
  }),
  said(6, { kind: "Permission", tool: "Bash", input: clip('{"command":"git push --force"}') }),
  said(7, { kind: "Interrupted" }),
  said(8, { kind: "Reply", text: clip("I stopped.\nTell me what to do."), model: "opus" }),
];
const agentRun = {
  run: "r",
  agent: "Claude" as const,
  model: "opus",
  activity: { kind: "AwaitingHuman" as const, since_ms: 8, wait: { kind: "Interrupted" as const } },
  calls_since_plan_change: 1,
};
/** Pages `list` as the host does. */
const pager = (list: () => ConversationEntry[]) => (input: unknown): ConversationPage => {
  const q = input as ConversationQuery;
  const all = list();
  const inside = all.filter((e) => (q.from === null || e.cursor >= q.from) && (q.before === null || e.cursor < q.before));
  const picked = q.from === null ? inside.slice(-q.limit) : inside.slice(0, q.limit);
  const first = picked[0];
  return {
    entries: picked,
    earlier: first !== undefined && all.some((e) => e.cursor < first.cursor),
    later: q.from !== null && inside.length > q.limit,
    total: all.length,
  };
};
const kinds = () => screen.getAllByRole("article").map((a) => a.className.split(" ")[1]);

describe("Conversation", () => {
  it("shows every entry in the agent's own words, each call with how it ended", async () => {
    const host = fakeHost();
    host.answer("conversation", pager(() => talk));
    host.push("job", pulse({ agents: [agentRun] }));
    const user = show(host, { screen: "conversation", job });
    expect(host.inputs("conversation")[0]).toEqual({ job, from: null, before: null, limit: 60 });
    const all = screen.getAllByRole("article");
    expect(all).toHaveLength(7);
    const entries = (i: number) => {
      const e = all[i];
      if (e === undefined) throw new Error(`no entry ${String(i)}`);
      return e;
    };
    expect(within(entries(0)).getByText("argus pressed")).toBeTruthy();
    expect(within(entries(0)).getByText("↓ ⏎")).toBeTruthy();
    expect(within(entries(1)).getByText("Fix the retry")).toBeTruthy();
    const call = entries(3);
    expect(within(call).getByText("cargo test")).toBeTruthy();
    expect(within(call).getByText("failed · 1.4s")).toBeTruthy();
    expect(within(call).getByText(/"description": "run tests"/)).toBeTruthy();
    expect(within(call).getByText("test lease ... FAILED")).toBeTruthy();
    expect(within(call).getByText("1,200 more characters are in the raw log.")).toBeTruthy();
    expect(within(call).getByRole("link", { name: "Raw →" }).getAttribute("href")).toBe("#/jobs/j1/raw/fact/src-1%3A4.0");
    // The rest of a cut output is in the result's own record, which may be in another log.
    expect(within(call).getByRole("link", { name: "Output in the raw log →" }).getAttribute("href")).toBe("#/jobs/j1/raw/fact/src-1%3A5.0");
    expect(within(entries(4)).getByText("Asked to use Bash: git push --force")).toBeTruthy();
    // A reply is the agent's, named as the job screen names it, with every line kept.
    expect(within(entries(6)).getByText("claude:opus")).toBeTruthy();
    expect(entries(6).querySelector(".pre")?.textContent).toBe("I stopped.\nTell me what to do.");

    await user.click(button("Messages only"));
    expect(kinds()).toEqual(["Typed", "Prompt", "Permission", "Interrupted", "Reply"]);
  });

  it("never calls a call running once its run ended, and says when its result does not read", () => {
    const host = fakeHost();
    const call = (n: number, state: CallState) => said(n, { kind: "ToolCall", call: `t${String(n)}`, name: "Bash", input: clip('{"command":"sleep 99"}'), state });
    host.answer("conversation", pager(() => [call(1, { kind: "NoResult", at_ms: 9 }), call(2, { kind: "Unreadable", fact: "src-2:3.0", what: "its log was removed" })]));
    show(host, { screen: "conversation", job });
    const [ended, gone] = screen.getAllByRole("article");
    expect(ended && within(ended).getByText("no result · its run ended")).toBeTruthy();
    expect(gone && within(gone).getByText("result unreadable")).toBeTruthy();
    expect(gone && within(gone).getByRole("link", { name: "Result in the raw log →" }).getAttribute("href")).toBe("#/jobs/j1/raw/fact/src-2%3A3.0");
  });

  it("says a thought was kept without its words instead of showing an empty entry", () => {
    const host = fakeHost();
    // As Claude Code 2.1.329 records it: a signature and an empty text.
    host.answer("conversation", pager(() => [said(1, { kind: "Thinking", text: clip("") })]));
    show(host, { screen: "conversation", job });
    const [thought] = screen.getAllByRole("article");
    expect(thought && within(thought).getByText("Thought here; the agent's log keeps none of the words.")).toBeTruthy();
  });

  it("shows a new entry as it comes", () => {
    const host = fakeHost();
    let list = talk;
    host.answer("conversation", pager(() => list));
    show(host, { screen: "conversation", job });
    expect(screen.getAllByRole("article")).toHaveLength(7);
    expect(screen.queryByRole("button", { name: "Show earlier entries" })).toBeNull();
    list = [...talk, said(9, { kind: "Reply", text: clip("Done."), model: null })];
    act(() => {
      host.again("conversation");
    });
    expect(kinds()).toEqual(["Typed", "Prompt", "Thinking", "ToolCall", "Permission", "Interrupted", "Reply", "Reply"]);
  });

  it("offers a jump to the newest entry only when a newer one came while reading above", async () => {
    const host = fakeHost();
    const many = Array.from({ length: 70 }, (_, i) => said(i + 1, { kind: "Reply", text: clip(`r${String(i + 1)}`), model: null }));
    let list = many;
    host.answer("conversation", pager(() => list));
    const user = show(host, { screen: "conversation", job });
    expect(screen.getAllByRole("article")).toHaveLength(60);
    // The reader scrolls up, away from the end.
    Object.defineProperty(document.documentElement, "scrollHeight", { configurable: true, value: 5000 });
    act(() => {
      window.dispatchEvent(new Event("scroll"));
    });
    await user.click(button("Show earlier entries"));
    expect(host.inputs("conversation")).toContainEqual({ job, from: null, before: many[10]?.cursor, limit: 100 });
    expect(screen.getAllByRole("article")).toHaveLength(70);
    expect(screen.queryByRole("button", { name: "Show earlier entries" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Jump to the newest" })).toBeNull();

    list = [...many, said(71, { kind: "Reply", text: clip("Done."), model: null })];
    act(() => {
      host.again("conversation");
    });
    expect(screen.getAllByRole("article")).toHaveLength(71);
    expect(button("Jump to the newest")).toBeTruthy();
    Reflect.deleteProperty(document.documentElement, "scrollHeight");
  });
});

describe("Review", () => {
  it("leads to a verdict on the snapshot being read, even after a newer one arrives", async () => {
    const host = fakeHost();
    host.push("review", review("old"));
    const user = show(host, { screen: "review", job });
    const verdict = () => screen.getByRole("link", { name: /Give a verdict/ }).getAttribute("href");
    expect(verdict()).toBe("#/jobs/j1/decide/old");
    act(() => {
      host.push("review", review("new"));
    });
    expect(verdict()).toBe("#/jobs/j1/decide/old");
    await user.click(button("Show the new snapshot"));
    expect(verdict()).toBe("#/jobs/j1/decide/new");
  });

  it("drafts a comment on the new file's line, and keeps the text when saving fails", async () => {
    const host = fakeHost();
    let fail = true;
    host.answer("open_thread", () => {
      if (fail) throw new Error("connection lost");
      return ACK();
    });
    host.push("review", review("t"));
    const user = show(host, { screen: "review", job });
    await user.click(button("Comment on line 49"));
    await user.type(screen.getByRole("textbox", { name: "Draft comment on line 49" }), "why?");
    await user.click(button("Save draft"));
    expect((await screen.findByRole("alert")).textContent).toBe("connection lost");
    expect(screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Draft comment on line 49" }).value).toBe("why?");

    fail = false;
    await user.click(button("Save draft"));
    expect(screen.queryByRole("textbox", { name: /Draft comment/ })).toBeNull();
    const [first, second] = host.inputs("open_thread");
    expect(first).toMatchObject({ job, anchor: { kind: "Code", tree: "t", path: "src/lease.rs", start: 49, end: 49 }, body: "why?" });
    expect(second).toEqual(first);
  });

  it("asks exactly the models typed, and nothing while one is misspelled", async () => {
    const host = fakeHost();
    host.answer("presets", () => ({ default: "default", presets: [] }));
    host.answer("request_review", () => ({ runs: [] }));
    host.push("review", review("t"));
    const user = show(host, { screen: "review", job });
    await user.selectOptions(screen.getByRole("combobox", { name: "Reviewers" }), "models");
    const models = screen.getByRole("textbox", { name: /Models/ });
    await user.type(models, "claude:opus, codx:gpt-5");
    expect(button("Review the latest snapshot").hasAttribute("disabled")).toBe(true);
    await user.clear(models);
    await user.type(models, "claude:opus, codex:gpt-5:high");
    await user.click(button("Review the latest snapshot"));
    expect(host.inputs("request_review")).toEqual([
      expect.objectContaining({
        job,
        lens: "General",
        focus: null,
        reviewers: {
          kind: "Models",
          models: [
            { agent: "Claude", model: "opus", effort: null },
            { agent: "Codex", model: "gpt-5", effort: "High" },
          ],
        },
      }),
    ]);
  });
});

describe("Decide", () => {
  const decide = (host: FakeHost, tree: string | null) => show(host, { screen: "decide", job, tree });
  const sent = (tree: string | null, verdict: Verdict, note: string) => expect.objectContaining({ job, tree, verdict, note }) as unknown;

  it("takes no verdict on a snapshot that is no longer the head", () => {
    const host = fakeHost();
    host.push("review", review("seen"));
    decide(host, "seen");
    expect(screen.getByRole("radio", { name: /Approve/ })).toBeTruthy();
    act(() => {
      host.push("review", review("newer"));
    });
    expect(screen.getByRole("alert").textContent).toContain("The code changed");
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("sends feedback only after showing the host's exact text for this note", async () => {
    const host = fakeHost();
    host.answer("preview_feedback", (input) => {
      const { note } = input as { note: string };
      return note === "" ? { text: "", comments: 0 } : { text: `${note}\n\n- a.rs:1: x\n`, comments: 1 };
    });
    host.answer("decide", ACK);
    host.push("review", review("seen"));
    const user = decide(host, "seen");
    expect(await screen.findByText(/Nothing to send/)).toBeTruthy();
    expect(button("Request changes").hasAttribute("disabled")).toBe(true);
    await user.type(screen.getByRole("textbox", { name: "Note" }), "fix");
    expect((await screen.findByLabelText("Feedback preview")).textContent).toBe("fix\n\n- a.rs:1: x\n");
    await user.click(button("Request changes"));
    expect(host.inputs("decide")).toEqual([sent("seen", "RequestChanges", "fix")]);
  });

  it("asks for the preview again when the drafts may have changed", async () => {
    const host = fakeHost();
    let text = "one";
    host.answer("preview_feedback", () => ({ text, comments: 1 }));
    host.push("review", review("seen", { drafts: 1 }));
    decide(host, "seen");
    await screen.findByText("one");
    text = "one and two";
    act(() => {
      host.push("review", review("seen", { drafts: 2 }));
    });
    expect(await screen.findByText("one and two")).toBeTruthy();
  });

  it("shows what stays open, approves, and merges only in a second step", async () => {
    const host = fakeHost();
    host.answer("decide", ACK);
    host.answer("merge", () => ({ job, run: "m" }));
    host.push("review", review("seen", { drafts: 3 }));
    const user = decide(host, "seen");
    await user.click(screen.getByRole("radio", { name: /Approve/ }));
    expect(screen.getByText("Checks: 1 open")).toBeTruthy();
    expect(screen.getByText("1 comment not addressed")).toBeTruthy();
    expect(screen.getByText(/drafts \(3\) will not be sent/)).toBeTruthy();
    await user.click(button("Approve this snapshot"));
    expect(host.inputs("decide")).toEqual([sent("seen", "Approve", "")]);
    expect(host.inputs("merge")).toEqual([]);

    act(() => {
      host.push("review", review("seen", { state: { kind: "Approved" }, can_merge: true }));
    });
    await user.click(button("Merge"));
    expect(host.inputs("merge")).toEqual([{ job, tree: "seen" }]);
  });

  it("offers no merge the host would refuse", () => {
    const host = fakeHost();
    host.push("review", review("seen", { state: { kind: "Approved" }, can_merge: false }));
    decide(host, "seen");
    expect(button("Merge").hasAttribute("disabled")).toBe(true);
  });

  it("explains a head that moved just before the verdict arrived", async () => {
    const host = fakeHost();
    // The host's own error, as a transport rejects with it.
    host.answer("decide", () => Promise.reject(Object.assign(new Error(), { kind: "StaleHead", head: "newer" })));
    host.push("review", review("seen"));
    const user = decide(host, "seen");
    await user.click(screen.getByRole("radio", { name: /Approve/ }));
    await user.click(button("Approve this snapshot"));
    expect((await screen.findByRole("alert")).textContent).toContain("Nothing was recorded");
  });

  it("can only abandon a job without a snapshot", async () => {
    const host = fakeHost();
    host.answer("decide", ACK);
    host.push("review", review(null, { headline: null, agenda: [] }));
    const user = decide(host, null);
    expect(screen.getByRole("radio", { name: /Approve/ }).hasAttribute("disabled")).toBe(true);
    await user.click(button("Abandon this job"));
    expect(host.inputs("decide")).toEqual([sent(null, "Abandon", "")]);
  });
});

describe("Checks", () => {
  const check: CheckCard = {
    run: "c1",
    target: { kind: "Tla", spec: "specs/Lease.tla", config: null },
    engine: "JavaTlc",
    tree: "t",
    applicability: { kind: "Current" },
    verdict: { kind: "Refuted", summary: "Invariant Tracked is violated.", trace: ["1: <Initial predicate>", "2: <Start>"] },
    evidence: [],
    preview_url: null,
  };

  it("shows the whole counterexample in order", () => {
    const host = fakeHost();
    host.push("review", review("t", { checks: [check] }));
    show(host, { screen: "checks", job });
    const result = screen.getByRole("article", { name: "Refuted: specs/Lease.tla" });
    expect(within(result).getByText("Invariant Tracked is violated.")).toBeTruthy();
    expect(within(result).getAllByRole("listitem").map((s) => s.textContent)).toEqual(["1: <Initial predicate>", "2: <Start>"]);
  });

  it("requests the check as typed, leaving out what is empty", async () => {
    const host = fakeHost();
    host.answer("request_check", () => ({ job, run: "c2" }));
    host.push("review", review("t"));
    const user = show(host, { screen: "checks", job });
    await user.type(screen.getByRole("textbox", { name: "Spec" }), "a.tla");
    await user.click(button("Check the latest snapshot"));
    await user.click(button("Lean"));
    await user.type(screen.getByRole("textbox", { name: "Lean project" }), "proofs");
    await user.type(screen.getByRole("textbox", { name: /Files/ }), "A.lean{enter}{enter} B.lean ");
    await user.click(button("Check the latest snapshot"));
    expect(host.inputs("request_check")).toMatchObject([
      { job, check: { kind: "Tla", spec: "a.tla", config: null, engine: "JavaTlc", workers: null } },
      { job, check: { kind: "Lean", root: "proofs", files: ["A.lean", "B.lean"] } },
    ]);
  });
});

describe("Timeline", () => {
  it("ends at the job's last activity, moves back, and asks for windows when zoomed", async () => {
    const host = fakeHost();
    host.answer("timeline", () => ({ items: [], buckets: [{ start_ms: 0, width: "M15", tool_calls: 6, tool_errors: 1, summary: "It went well." }] }));
    host.push("job", pulse({ updated_ms: 100_000_000 }));
    const user = show(host, { screen: "timeline", job });
    const span = 90 * 60_000;
    const to_ms = 100_000_001;
    expect(host.inputs("timeline")).toEqual([{ job, from_ms: to_ms - span, to_ms, bucket: null }]);
    await user.click(button("Earlier"));
    expect(host.inputs("timeline").at(-1)).toEqual({ job, from_ms: to_ms - 2 * span, to_ms: to_ms - span, bucket: null });
    await user.click(button("Later"));
    await user.click(button("15 min"));
    expect(host.inputs("timeline").at(-1)).toMatchObject({ to_ms, bucket: "M15" });
    expect(await screen.findByText("It went well.")).toBeTruthy();
    expect(screen.getByText(/A summary can be wrong/)).toBeTruthy();
  });
});

describe("Raw log", () => {
  const record = (fact: string, text: string) => ({
    fact,
    source: "s1",
    format: "Json",
    stamp: "1",
    text,
    is_utf8: true,
    repeat: false,
    reading: { read: text },
  });

  it("shows stored text as it is, and reads on from where the page ended", async () => {
    const host = fakeHost();
    host.answer("raw", (input) =>
      (input as { around_fact: string }).around_fact === "f1"
        ? { records: [record("f1", '{"a":  1}\n')], next: "f2" }
        : { records: [record("f2", "<b>two</b>")], next: null },
    );
    const user = show(host, { screen: "raw", job, fact: "f1", source: null });
    const first = await screen.findByRole("article", { name: "Record f1" });
    expect(first.textContent).toContain('{"a":  1}\n');
    await user.click(button("Load more"));
    expect((await screen.findByRole("article", { name: "Record f2" })).textContent).toContain("<b>two</b>");
    expect(host.inputs("raw")).toEqual([
      { job, source: null, around_fact: "f1", limit: 50 },
      { job, source: "s1", around_fact: "f2", limit: 50 },
    ]);
  });

  it("asks for nothing until there is a place to start", () => {
    const host = fakeHost();
    host.push("review", review("t", { window: ["f9"] }));
    show(host, { screen: "raw", job, fact: null, source: null });
    expect(host.inputs("raw")).toEqual([]);
    expect(screen.getByRole("link", { name: /edits that made/ }).getAttribute("href")).toBe("#/jobs/j1/raw/fact/f9");
  });
});

describe("Assets", () => {
  it("shows large counts exactly and links evidence to its record", async () => {
    const host = fakeHost();
    const row = { key: "opus", runs: 2, prompts: "1", tool_calls: "2", tool_errors: "0", output_tokens: "999", human_inputs: "0" };
    host.answer("stats", () => ({ period_from_ms: 0, period_to_ms: 1, exact: false, rows: [{ ...row, input_tokens: "9007199254740993" }] }));
    host.answer("candidates", () => ({
      candidates: [{ id: "c", name: "record-first", description: "d", why: "w", body: "b", evidence: ["j9/src-1:7.0"] }],
    }));
    host.answer("accept_candidate", () => ({ job: "", run: "w" }));
    const user = show(host, { screen: "assets" });
    expect(await screen.findByText("9,007,199,254,740,993")).toBeTruthy();
    expect(screen.getByText(/Only the whole hours/)).toBeTruthy();
    expect((await screen.findByRole("link", { name: "j9/src-1:7.0" })).getAttribute("href")).toBe("#/jobs/j9/raw/fact/src-1%3A7.0");

    const target = screen.getByRole("textbox", { name: /Skills directory/ });
    await user.type(target, "skills");
    expect(button("Write skill").hasAttribute("disabled")).toBe(true);
    await user.clear(target);
    await user.type(target, "/skills");
    await user.click(button("Write skill"));
    expect(host.inputs("accept_candidate")).toEqual([expect.objectContaining({ candidate: "c", name: "record-first", body: "b", target: "/skills" })]);
  });
});

describe("New job", () => {
  it("starts one job per agent, then opens Glance", async () => {
    const host = fakeHost();
    host.answer("start_jobs", () => ({ jobs: ["a", "b"] }));
    const user = show(host, { screen: "new" });
    await user.type(screen.getByRole("textbox", { name: "Title" }), "retry");
    await user.type(screen.getByRole("textbox", { name: "Prompt" }), "add retry");
    await user.type(screen.getByRole("textbox", { name: "Repository" }), "/repo");
    await user.click(button("Add an agent"));
    await user.click(button("Start 2 jobs"));
    expect(host.inputs("start_jobs")).toEqual([
      expect.objectContaining({
        title: "retry",
        prompt: "add retry",
        repo: "/repo",
        base: null,
        agents: [
          { agent: "Claude", model: null },
          { agent: "Codex", model: null },
        ],
      }),
    ]);
    expect(window.location.hash).toBe("#/");
  });

  it("imports a session and opens its job", async () => {
    const host = fakeHost();
    host.answer("import", () => ({ job: "j7", run: "r" }));
    const user = show(host, { screen: "new" });
    await user.click(button("Import a session"));
    await user.type(screen.getByRole("textbox", { name: "Transcript file" }), "/s.jsonl");
    await user.type(screen.getByRole("textbox", { name: /Repository/ }), "/repo");
    await user.click(button("Import session"));
    expect(host.inputs("import")).toEqual([{ transcript: "/s.jsonl", agent: "Claude", repo: "/repo", title: null }]);
    expect(window.location.hash).toBe("#/jobs/j7/job");
  });
});
