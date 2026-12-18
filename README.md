# Trail

Trail keeps a log of where you left off on each of your projects: what you did, what to do next, and a plan of the work still left.

Your AI coding agents (Claude Code, Codex, ...) read and write the same log from the command line. Switch from one agent to another, or come back to a project after a week, and the context is already there. No re-explaining, no ever-growing markdown file. You read the history in a terminal UI, one place for all your projects.

![Claude Code logging an update via Trail's Stop hook, Codex picking it up via SessionStart, and the Trail TUI](assets/demo.gif)

## Install

Homebrew (macOS and Linux x86_64):

```sh
brew install KayraBulbul/tap/trail
```

Cargo (crates.io):

```sh
cargo install trail-cli
```

Arch Linux (AUR):

```sh
yay -S trail-bin
```

Install script (Linux / macOS):

```sh
curl -fsSL https://raw.githubusercontent.com/KayraBulbul/Trail/main/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/KayraBulbul/Trail/main/install.ps1 | iex
```

The install scripts download the latest release and check it against the release's SHA256 checksums before installing. Run `trail update` to update direct installs later (`brew upgrade trail`, `cargo install trail-cli`, or your AUR helper for package-manager installs). The TUI also lets you know when a new version is out.

## Getting started

Run `trail` to open the TUI.

1. Press `A` to add a project. Give it a name and the folder it lives in.
2. Press `Enter` to open it.
3. Press `a` to write an update: a title, what you did, and what to do next. `Shift+Enter` starts a new line.

The Latest Update pane always shows the newest update. Press `u` to see all of them, and `?` for every key.

Under it, the Plan pane lists the work still to do, which stays put from one update to the next. Press `Ctrl+j` to focus it, `a` to add an item, and `x` when one is done (`X` drops it instead). Done and dropped items are kept: `c` shows them, and `r` reopens one. `J` / `K` move an item down or up.

| Key | Action |
| --- | --- |
| `A` | New project |
| `Enter` | Open the selected project |
| `a` | New update |
| `e` | Edit the update being shown |
| `u` | All updates for the open project |
| `g` | Git view (git projects only, from the Latest Update pane) |
| `g` / `G` | First / last item in a list, or top / end of the text |
| `Backspace` | Go back (from the update table, the git view or help) |
| `d` | Delete the selected project, update or plan item |
| `j` / `k` | Move or scroll |
| `Ctrl+h` / `Ctrl+l` | Focus Projects / Latest Update |
| `Ctrl+j` / `Ctrl+k` | Focus the Plan / go back to Latest Update. In the update table, focus the Preview to scroll it / go back to the table |
| `x` / `X` / `r` | Mark the selected plan item done / dropped, or reopen it |
| `J` / `K` | Move the selected plan item down / up |
| `c` | Show or hide done and dropped plan items |
| `?` | Help, from any page except the forms. `Backspace` closes it |
| `q` | Quit |

You can also use the mouse. Click a project (or a branch or commit in the git view) to open it, click a pane to focus it, and scroll to move through whatever is under the cursor. Every key shown in the help row at the bottom, and in prompts and popups, can be clicked instead of pressed. In the update table, the first click selects a row and the second opens it.

Mouse support captures clicks, so to select text in the terminal, hold `Shift` while dragging (`Option` on macOS in some terminals).

## Using Trail with AI agents

Agents forget everything between sessions, and instructions in `AGENTS.md` or `CLAUDE.md` get skipped. Install Trail's lifecycle hooks once globally so agents receive project context automatically at startup and get prompted to record an update after making changes:

```sh
trail hooks install
```

This adds `SessionStart` and `Stop` hooks to Claude Code (`~/.claude/settings.json`) and Codex (`~/.codex/hooks.json`). You can target one agent (`trail hooks install claude` or `trail hooks install codex`), preview the JSON first (`trail hooks print`), or remove them later (`trail hooks uninstall`). In Codex, run `/hooks` once to review and trust the new hooks.

- `SessionStart` prints `trail status` into the agent's context when a session starts.
- `Stop` checks whether git changes happened in this project during the session without a matching `trail add`. Read-only Q&A turns stay quiet, and the hook exits quietly outside Trail projects.

If the folder isn't a Trail project yet, run `trail init` in it (or add it in the TUI).

### Over MCP

Agents that support [MCP](https://modelcontextprotocol.io) can use Trail as tools instead of shell commands. `trail mcp` runs the server; add it once and it works in every project:

Claude Code:

```sh
claude mcp add --scope user trail -- trail mcp
```

Codex (`~/.codex/config.toml`):

```toml
[mcp_servers.trail]
command = "trail"
args = ["mcp"]
```

The agent gets six tools: `trail_status`, `trail_log`, `trail_add`, `trail_plan`, `trail_plan_edit` and `trail_projects`. They work like the commands below and return the same JSON as `--json`. There are no tools to create projects or to edit or delete updates and plan items.

### With `AGENTS.md` or `CLAUDE.md`

For agents that do not support hooks, append Trail's short instructions to your project's `AGENTS.md` or `CLAUDE.md`:

```sh
trail agents >> AGENTS.md
```

The instructions tell the agent to never edit or delete updates, and to keep the plan to real pieces of work rather than small TODOs. Agents can add, finish and drop plan items, but editing and deleting them stays in the TUI, with you.

## Command line

The commands below work from a project's folder (or any subfolder).

| Command | What it does |
| --- | --- |
| `trail status` | The project for this folder, its git state, the latest update, and the open plan |
| `trail log [-n 5]` | The most recent updates, newest first |
| `trail add --title "..." --body "..." [--next "..."] [--done 3,5]` | Write an update. Records the current git branch and commit. Use `--body -` to read the body from stdin. `--done` marks those plan items done by this update |
| `trail plan [--all]` | The open plan items, in order. `--all` includes done and dropped ones |
| `trail plan add "..." ["..."]` | Add items to the end of the plan |
| `trail plan done <id>...` / `trail plan drop <id>...` | Mark items done, or drop them |
| `trail projects` | List all projects |
| `trail init [--name ...]` | Make the current folder a project (named after the folder by default) |
| `trail hooks install\|uninstall\|print [claude\|codex]` | Install, remove, or preview Claude Code and Codex lifecycle hooks |
| `trail hook [session-start\|stop]` | Handle a Claude Code or Codex hook event on stdin |
| `trail agents` | Print instructions for AI agents |
| `trail mcp` | Run an MCP server for AI agents (see above) |
| `trail update` | Install the latest version |

- `-p <name>` on `status`, `log`, `add` and `plan` picks a project by name instead of by folder.
- `plan add`, `plan done`, `plan drop` and `add --done` change nothing if any item or id is wrong (empty, unknown, already closed, or from another project).
- `--json` on any command prints JSON instead of text. Missing values are `null`.
- If a folder is inside more than one project, the deepest one is used.

## Git

If a project's directory is inside a git repository, Trail detects it automatically. You need `git` installed; without it, Trail works as usual without the git features.

- Git projects are marked with `git` in the Projects list.
- The Latest Update pane shows the current branch, how many files have changed, and when the last commit was made.
- Every new update records the branch and commit it was written on.
- Press `g` in the Latest Update pane of an open git project to browse its branches and commits and view their diffs. This is read-only: Trail never checks out branches or changes your repository.

If the project directory is a subfolder of a repository, Trail only shows commits and changes inside that folder.

Git view keys:

| Key | Action |
| --- | --- |
| `j` / `k` | Move through branches or commits, or scroll the diff |
| `g` / `G` | First / last branch or commit, or top / end of the diff |
| `Enter` | Open a branch's commits, or a commit's diff |
| `Ctrl+h` / `Ctrl+l` | Focus the list / the diff |
| `r` | Refresh |
| `Backspace` | Go back (diff → commits → branches → close) |
| `q` | Quit |

## Your data

Everything is stored locally in a single SQLite database. Nothing is sent anywhere. The only network requests are the update check and `trail update`, which talk to GitHub releases.

| OS | Database |
| --- | --- |
| Linux | `~/.local/share/trail/trail.db` |
| macOS | `~/Library/Application Support/trail/trail.db` |
| Windows | `%LOCALAPPDATA%\trail\trail.db` |

To uninstall, remove Trail with the package manager you used (`brew uninstall trail`, `cargo uninstall trail-cli`, or `sudo pacman -R trail-bin`) or delete the `trail` binary (`~/.local/bin/trail` on Linux and macOS, `%LOCALAPPDATA%\Programs\trail` on Windows). If you want to remove your data too, delete the `trail` folder above.

## Contributing

Bug reports and ideas are welcome in [issues](https://github.com/KayraBulbul/Trail/issues). Please read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request.

## License

[MIT](LICENSE)
