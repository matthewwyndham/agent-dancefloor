# dancefloor

A terminal dashboard for your live Claude Code, Codex, and Pi sessions. It is `lazydocker` for agents.

![dancefloor dashboard](screenshot.png)

## Features

- **Finds every live session** of Claude Code, Codex, and Pi on this machine.
- **Shows the status** of each session: waiting for you, busy, or idle.
- **Shows context use** as a coloured bar per session.
- **Lists subagents** and opens the full thread of each one.
- **Streams the session trace**, newest first: prompts, thinking, replies, tool calls, and
  results. You can open a trace or copy its text.
- **Opens the trajectory explorer** in your browser. It shows the full run: each turn, each
  model step, the thinking behind each tool call, the results, the subagents, and the time and
  tokens of each step.
- **Writes an AI summary** of a run when you ask for it.
- **Opens the raw log** in your editor.
- **Prints a plain-text table** with `--once`, for scripts and pipes.
- **Read-only.** It reads local files. It does not change agent state. It calls a model only
  when you press `S`.

## Install

```sh
cargo install --path .
```

The binary goes to `~/.cargo/bin/dancefloor`.

## Use

```sh
dancefloor                        # the dashboard
dancefloor --once                 # one plain-text table, then exit
dancefloor --interval 5           # refresh every 5 seconds instead of 2
dancefloor --context-limit 1m     # pin the context window for every session
dancefloor --context-default 1m   # the window to assume when a session proves nothing
dancefloor explore <session-id>   # open the trajectory explorer for any session
```

- A token count can be `1m`, `200k`, or `750000`.
- All flags also accept `--flag=value`.
- `--interval` (or `-i`) takes 1 to 3600 seconds.
- `-h` shows help. `-V` shows the version.

### The `--once` table

The table has these columns: status, client, name, directory, context %, model, and uptime.
Provider errors go to stderr, so the table stays clean in a pipe.

## The session list

Each row shows:

- **Status glyph:**
  - `●?` (yellow): the session waits for you.
  - `●`: busy.
  - `○`: idle.
- **Name** of the session. This is the session title when there is one. If not, it is the
  name that the client gives, or else the directory.
- **Context bar and percent:**
  - Green: below 60%.
  - Yellow: 60% to 85%.
  - Red: 85% and above.

Press `s` to change the sort order:

- **Status:** waiting sessions first, then busy, then idle. Ties sort by name.
- **Context:** fullest first.
- **Cost:** most expensive first. Sessions with no bill go last.
- **Uptime:** longest-running first.
- **Directory:** A to Z.

## Keys

### Session list and panes

| Key                     | Action                                                     |
| ----------------------- | ---------------------------------------------------------- |
| `j` `k` `↑` `↓`         | Move between sessions, or move the cursor in a focused pane |
| `enter`                 | Focus the pane, then open the trace or agent under the cursor |
| `esc`                   | Go back to the session list. From the list, quit.          |
| `/`                     | Filter the Activity pane                                   |
| `tab` `l` `→`           | Next pane                                                  |
| `shift-tab` `h` `←`     | Previous pane                                              |
| `1` to `5`              | Go to Detail, Agents, Prompt, Usage, or Activity           |
| `o`                     | Open the raw session log in your editor                    |
| `O`                     | Open the trajectory explorer in your browser               |
| `S`                     | Write an AI summary, then open the explorer                |
| `s`                     | Change the sort order                                      |
| `r`                     | Refresh now                                                |
| `?`                     | Help                                                       |
| `q` `ctrl-c`            | Quit                                                       |

The coloured border shows which half has the keys: the session list or the pane.

### Activity filter

| Key                     | Action                                 |
| ----------------------- | -------------------------------------- |
| any text                | Change the filter                      |
| `↑` `↓`                 | Move the cursor                        |
| `enter`                 | Keep the filter and browse the list    |
| `esc`                   | Clear the filter                       |
| `ctrl-u`                | Erase the filter text                  |

With a filter set, `esc` in the pane clears the filter first.

### Open agent thread

| Key                     | Action                       |
| ----------------------- | ---------------------------- |
| `j` `k` `↑` `↓`         | Scroll one line              |
| `space` `pgdn`          | Page down                    |
| `b` `pgup`              | Page up                      |
| `g` `home`              | Go to the top                |
| `G` `end`               | Go to the end                |
| `o`                     | Open the agent's raw log     |
| `esc` `enter` `q`       | Close the thread             |

### Open trace

| Key                     | Action                         |
| ----------------------- | ------------------------------ |
| `j` `k` `↑` `↓`         | Show the next or previous trace |
| `y`                     | Copy the full text             |
| `esc` `enter` `q`       | Close the trace                |

## The panes

Under 90 columns, the session list goes above the panes.

### 1. Detail

- Session name and status, and how long it has had that status.
- Context use as a bar.
- Directory, git branch, worktree, and pull request.
- Model and permission mode.
- Uptime, and CPU and memory of the process.

### 2. Agents

- One row for each subagent that the session started.
- Each row shows the agent type, its prompt or skill, and how long it has been idle.
- Press `enter` on an agent to open its thread: the prompt, the thinking, the tool calls, and
  the replies.
- The thread reloads when the agent writes more.

### 3. Prompt

- The last prompt that the user sent.
- The session title above it.

### 4. Usage

- The context bar.
- The bill for the full session: the cost, the lines added and removed, the API time, the
  tool time, and the cost of each model.
- The newest request, split into input, cache read, cache write, and output tokens.
- Totals for recent activity in the part of the transcript that was read.
- The bill comes from a `cost-state` line. Claude Code writes this line one time for each run,
  when the session stops. A session that you did not resume yet has no bill.

### 5. Activity

- The recap that Claude writes when you leave a session. A recap is a `/config` setting, so
  most sessions do not have one.
- The skill or MCP tool that drives the turn.
- The length of the last turn.
- The files that the session edited.
- Every trace, newest first: your prompts, the thinking, the replies, the tool calls, and the
  tool results. Each trace uses one row.
- When the pane has focus, the bottom of the screen shows the full text of the row under the
  cursor.
- Press `enter` to open a trace. Press `y` to copy its full text.
- Press `/` to filter the list. The list changes as you type. An empty filter shows
  examples.
  - `type:reply` keeps one type of trace. The types are `you`, `thinking`, `reply`, `tool`,
    `result`, and each tool name, such as `type:bash`.
  - Two `type:` words keep traces of either type.
  - All other words must be in the trace. Case does not matter.
  - Example: `type:bash cargo` shows the Bash calls that run cargo.
- Codex encrypts most of its reasoning. Only the reasoning summaries show as thinking.

## Trajectory explorer

Press `O` to open the explorer for the selected session. You can also press `O` in an open
tool call or subagent thread. To open a session that has stopped, use the command line:

```sh
dancefloor explore <session-id>          # find the log by session id
dancefloor explore path/to/log.jsonl     # or give the log file
dancefloor explore <session-id> --summary --no-open
```

The explorer is one HTML file in `$TMPDIR/dancefloor/`. It works offline and loads nothing
from the network. It reads the full log, not only the tail. Press `O` again to rebuild it.

**Overview** shows the run at a glance:

- Wall time, working time, turns, model steps, tool calls, failed calls, tokens, and cost.
- The AI summary, if you made one. Each item links to the steps that support it.
- A timeline with one lane for each agent. It shows when the model worked and when tools ran.
  Long idle gaps are made short.
- Each turn: your prompt next to the final reply.
- Tools, with counts, failures, and average time. Click a tool to see only its calls.
- Files that the agents read or changed. Click a file to find the calls.
- The context window for each step, with the points where the context was compacted.
- Failed calls and subagents. Click a row to go to the step.

**Trajectory** shows each step in order:

- Each model step shows its thinking, its text, and its tool calls together.
- Click **why?** on a tool call to see the reasoning that came before it.
- Edits show as diffs. Shell calls show the command, the output, and stderr. Todo lists show
  as check lists.
- An `Agent` call can show the subagent thread in place, or open it as the main view.
- Presets: Everything, Conversation, Agent replies, Reasoning, and Tool calls.
- Toggles for prompts, replies, thinking, tools, results, and system events. Filters for one
  tool and for failed calls only. A text search that marks each match.
- The inspector shows the time, the model, the stop reason, the token use, and the raw data
  of the selected step.
- Copy a step or the full filtered view as Markdown.

Explorer keys: `j` `k` move between steps, `[` `]` move between turns, `e` `E` go to the next
or previous failed call, `/` search, `t` open all thinking, `r` show or hide results, `x` fold
tool calls, `i` inspector, `c` copy the step, `u` go to the parent agent, `?` help.

### AI summary

- Press `S` to summarize the selected session. The footer shows the progress.
- dancefloor sends a short form of the log to `claude -p`, with no tools. The summary has the
  outcome, the findings, the decisions, the problems, and the open items.
- When it is done, the explorer opens with the summary on top.
- The summary is kept in `~/.cache/dancefloor/summaries/`. The explorer tells you when the log
  has grown since the summary.
- `DANCEFLOOR_SUMMARY_MODEL` sets the model. The default is `sonnet`.
- `DANCEFLOOR_SUMMARIZER` sets the command to run in place of `claude`.

## Editor

- `o` uses `$VISUAL`, then `$EDITOR`, then `vi`. The dashboard waits until the editor closes.
- The explorer uses `$BROWSER`, then `xdg-open` (or `open` on macOS). The dashboard does not
  wait for the browser.

## Config

Set the default context window in `~/.config/dancefloor/config.json`. Then you do not need
`--context-default` on each run. `dancefloor` uses `$XDG_CONFIG_HOME` when it is set.

```json
{
  "default_context_limit": "1m"
}
```

- The value takes the same shorthand as the flag, or a plain number.
- `--context-default` overrides the file.
- A missing or incomplete file is not an error.

## Where the data comes from

`dancefloor` reads files that the clients already write. It does not call an API. It does not
write to Claude Code, Codex, or Pi state.

| Source | What it gives |
| ------ | ------------- |
| `~/.claude/sessions/<pid>.json` | The live session registry: pid, session id, directory, name, and status |
| `~/.claude/projects/<dir>/<session>.jsonl` | Token usage, model, title, branch, permission mode, worktree, pull request, last prompt, activity, and the session cost |
| `~/.claude/projects/<dir>/<session>/subagents/` | One `meta.json` for each subagent |
| `$CODEX_HOME/sessions/YYYY/MM/DD/rollout-*.jsonl` | Codex session metadata, lifecycle, messages, reasoning summaries, tools, and token events |
| `$CODEX_HOME/session_index.jsonl` | Codex thread names |
| `$PI_CODING_AGENT_SESSION_DIR` (or `~/.pi/agent/sessions`) | Pi session headers, active-branch messages, model changes, and tools |
| `ps` | CPU and memory for each session process |
| `wl-copy`, `xclip`, `xsel`, or `pbcopy` | The first one installed, to copy a trace |

- A registry file stays after its process stops. `dancefloor` checks each entry against `ps`,
  so a crashed session goes away on the next refresh.
- The process id identifies a session, not the directory. Two sessions often run in the same
  directory.
- Codex uses `$CODEX_HOME` (default `~/.codex`).
- Pi uses `$PI_CODING_AGENT_DIR` (default `~/.pi/agent`) and `$PI_CODING_AGENT_SESSION_DIR`
  (default its `sessions` directory).
- A missing provider directory counts as empty.
- A process with no transcript shows as a process-only row, where the client supports it.

## Known limits

### The context limit is a best guess

Claude Code records the base model id, such as `claude-opus-5`, even for the `[1m]`
long-context variant. So the log does not state the window. `dancefloor` uses the strongest
signal it has, in this order:

| Signal      | Where it comes from                                                  |
| ----------- | -------------------------------------------------------------------- |
| Override    | `--context-limit`                                                    |
| Observed    | Usage is already past 200k, so the window must be 1M                 |
| Recorded    | A `cost-state` line that billed this model at `[1m]`                 |
| Configured  | The model that Claude Code settings name for the session's directory |
| Declared    | `--context-default`, or the config file                              |
| Assumed     | Nothing else applies, so 200k                                        |

- A live session often has none of the first four signals:
  - Claude Code writes `cost-state` at shutdown. A running session has none, unless it
    resumed from a session that ended.
  - Settings only help when they name a `model`. Many people pick the model with `/model`.
- So a new 1M session shows as 200k until its usage passes 200k. Set
  `default_context_limit` to fix this.
- A `~` after the limit means it is the 200k fallback.

### Rate limits are not shown

Claude Code sends the 5-hour and 7-day figures to the status line hook on stdin. It does not
write them to disk, so other tools cannot read them.

### Recent activity covers only the transcript tail

- A transcript can grow very large, so `dancefloor` reads only the last megabyte.
- The Usage pane tells you this.
- The last prompt is the exception. `dancefloor` searches further back for it, because a long
  turn can push it out of that window.

## Develop

```sh
cargo test          # unit tests plus the render suite
cargo run -- --once
```

- The render suite draws the real UI on a test backend at six terminal sizes, down to 1x1.
- `ratatui` panics when a fixed-size region does not fit. So a new panel with an unguarded
  length constraint fails the tests, and does not break the app on a small terminal.
