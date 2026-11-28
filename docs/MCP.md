# Katniss's MCP server

`katniss mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server on stdio. It is not tied to any
model or agent: anything that can start a local MCP server (Claude Code, Codex, opencode, Cursor, your own client, a
test script) can use it. It holds no data of its own: each tool asks `katnissd`, over its socket, as an **agent**
connection, and the daemon decides what an agent may do.

## Point an agent at it

The server is the command `~/.local/bin/katniss mcp` (no arguments, no environment). In any client's MCP settings:

```json
{"mcpServers": {"katniss": {"command": "/home/alex/.local/bin/katniss", "args": ["mcp"]}}}
```

`katniss setup mcp` prints the exact change for Claude Code, Codex, Cursor and opencode and touches nothing.
`katniss setup mcp --agent <name> --apply` makes it (asks first, backs the file up as `<file>.bak.almanac-<time>`):

| Agent | What it changes | Revert |
|---|---|---|
| claude | `claude mcp add --scope user katniss -- katniss mcp` (the config dir in `CLAUDE_CONFIG_DIR`) | `claude mcp remove --scope user katniss` |
| codex | adds `[mcp_servers.katniss]` to `~/.codex/config.toml` | delete the table |
| cursor | adds `mcpServers.katniss` to `~/.cursor/mcp.json` | delete the entry |
| opencode | adds `katniss` to the `mcp` map in `~/.config/opencode/opencode.json` | delete the entry |

`katniss mcp tools` lists every tool. Nothing needs to be running except `katnissd`.

## What an agent can do

Everything Katniss stores is readable, in 52 tools: the work history (`search_memory`, `get_entity`,
`get_session_turns`, `list_commits`, `list_prs`, `list_features`, `project_context`, `get_day`, `activity_summary`), todos
and time, meetings with transcripts, the Inbox, and the local stores of **Slack** (`search_slack`), **Gmail**
(`search_mail`, `get_mail_thread`) and **Jira** (`list_jira_issues`, `get_jira_issue`), plus `katniss_status` to explain what is connected, `usage_report` (the subscription's use) and `katniss_doctor` (the health checks), and `find_by_name` (what a name or description the person said refers to).
Only what the person chose to follow is ever in those stores.

An agent may change Katniss's own data (`add_todo`, `update_todo`, `set_todo_status`, `snooze_todo`, `start_timer`,
`stop_timer`, `add_time`, `update_time_entry`, `delete_time_entry`) while **Katniss settings → Agents may change todos,
timers and time entries** is on (`mcp.allow_writes`, default on). Starting and stopping a call recording
(`start_recording`, `stop_recording`, `resume_recording`, `mark_moment`) needs `mcp.allow_recording` (default **off**).

Jira tasks can be edited too, as previews: `edit_jira_issue` (summary, description, priority, labels, story points, estimates, due date) and `move_jira_issue` (to a status by the name Jira shows; `list_jira_transitions` says which are allowed). Time is logged with `add_time`.

**An agent can never send.** `compose_mail` and `comment_on_jira` make a preview with the exact text; it waits in Katniss
(Compose mail → Waiting to send, or the Inbox) until the person presses ↵. The same goes for Jira worklogs that follow from
time an agent logs. There is no tool to confirm, discard, change a setting, sign in, purge or resolve an Inbox item, and the
daemon refuses all of those on an agent connection (error code `forbidden`) even if a program skips the MCP and speaks the
socket itself with `scope: "agent"`. A person at a terminal can still `katniss pending confirm <id>`.

## What leaves the machine

The MCP gives an agent text that Katniss stored (redacted when it was stored). Every string is redacted once more on the
way out, and a result is capped at `mcp.max_result_bytes` (20 KB): a longer answer loses the tail of its biggest list or the
end of its longest text and says `_truncated`. Clipboard history, window titles, screenshots, audio and secret files are not
tools. What the agent then does with the text is up to the agent and its provider: point only agents you trust at it, and
turn writes off (`katniss settings set mcp.allow_writes false`) for agents that shouldn't change anything.

## Protocol notes

stdio, newline-delimited JSON-RPC 2.0. Protocol versions 2025-06-18, 2025-03-26 and 2024-11-05. Capabilities: `tools` only
(`resources/list` and `prompts/list` answer empty). Every tool has `annotations` (`readOnlyHint` is true for reads), an
`inputSchema` with `additionalProperties: false`, and returns both `content` (JSON text) and `structuredContent`. Arguments
are validated before the daemon is called; a refusal or an empty result is `isError: true` with the reason in words, not a
protocol error. The client's name from `initialize` becomes the author (`agent:<name>`) of any preview it makes.
