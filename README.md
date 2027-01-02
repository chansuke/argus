<div align="center">
  <img src="crates/argus-app/icons/icon.svg" alt="" width="112">
  <h1>argus</h1>
  <p>Run coding agents in parallel, and see everything they do before you merge.</p>
</div>

argus is an agent development environment. Claude Code, Codex and other agents
run as their own processes, each in its own git worktree. argus keeps every byte
they write and puts your review first: what to look at, why the agent did it, and
what exactly you approved.

## What it does

| | |
|---|---|
| **Review first** | Hunks ranked by what needs your eyes, each tied to the agent's own words. AI review with the model you pick. |
| **A verdict means this code** | Approve, request changes or merge a snapshot, not whatever the diff is now. Also from your phone. |
| **Formal verification** | Lean and TLA+ checks run beside the tests, and their results sit in the review. |
| **Timeline** | What happened when, across every agent and every answer you gave. |
| **Raw logs** | The bytes the agent wrote, unsummarized, behind every item on screen. |
| **Conversations as assets** | Slice sessions by time, read the stats, and turn what you learn into skills. |

## Try it

You need Nix with flakes. The dev shell has Rust, Node, pnpm, Lean, TLA+ and the
Tauri libraries.

```sh
nix develop
cd crates/argus-app
cargo tauri dev
```

The same desktop app also builds natively for Windows and macOS; see
[Desktop builds](docs/desktop.md) for prerequisites, installers, platform icons
and the WSL2 backend connection.

Or run the host without a window, and drive it from the command line in another
terminal:

```sh
cargo run -p argus-host --bin argusd
```

```sh
cargo install --path crates/argus-cli
argus start-jobs ~/src/app "Add retry" "Add retry to the uploader" --agents claude,codex
argus overview
argus review <job>
```

`argus ops` lists every command, and `argus help <op>` shows its arguments.

## Read more

- [Why argus is shaped this way](docs/design/RATIONALE.md)
- [Architecture](docs/architecture.md)
- [Feature map](docs/feature-map.md)
- [How changes are verified](docs/verification.md)

## License

[0BSD](LICENSE). argus does not take pull requests; issues are welcome.
