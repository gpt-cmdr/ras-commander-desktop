# Should the Rust engines have an MCP server?

Status: accepted, 2026-12-25.

**Recommendation: no MCP server in the engines. Borrow terrio's and RustGIS's engineering, not
terrio's tool surface. Use MCP in one place: attaching an agent to this GUI's open window.**

## The three designs

| | terrio 0.x (`terrio mcp`) | RustGIS 0.12 (`rustgis-cli mcp`) | RAS Commander today |
|---|---|---|---|
| Tools | One per CLI command, its `--help` as the description | A few generic ones: search commands, run a command, look at the map | Five, read-only, text metadata |
| Tools listed | 109 | 12 | 5 |
| Size of the tool list | 387,840 characters, about 97,000 tokens | 14,266 characters, about 3,600 tokens | not measured |
| Computes | Yes | Yes | No: agents run Python or the CLI |
| Holds state | No, one child process per call | Yes, an open project | No |
| Limits on file access | None built in; relies on the client | Access levels, folder scope, approvals, audit log | Allowed roots, size and time limits |

The first two sizes were measured on 2026-12-25 by asking each installed server for `tools/list`;
tokens are characters divided by four. One terrio tool, `filter`, is 145,000 characters by itself.
Some clients load tool definitions on demand, which reduces that cost.

## MCP in the engines

For:

- Clients without a shell, such as Claude Desktop, could run an engine.
- Typed calls, cancellation and read-only hints come with the protocol.
- Easy to find and install.

Against:

- An agent with a shell already has all of it. `fast-unsteady capabilities` and `solve` take a path
  and return versioned JSON with distinct exit codes.
- Engine work is long, large and file-based. A solve can outlast a client's tool timeout, and its
  answer is an HDF file, not text.
- Code is the better record: a script can be rerun, reviewed and looped over 200 plans. A chain of
  tool calls cannot.
- Every tool definition takes context whether or not it is used.
- Five engines would mean five servers, each with its own path policy to secure and version.
- It would contradict `ras-commander-mcp`, whose contract says MCP does not compute, modify projects
  or read HDF.

## Worth borrowing

1. **One command registry behind every front end** (RustGIS). The window, CLI, Python and MCP all
   call the same commands. Here, `crates/core/src/commands.rs` defines the agent's commands once.
2. **Child process per job** (terrio). A crash stays the child's and cancelling is a kill. This GUI
   runs the engine that way.
3. **Generate, don't hand-write.** terrio builds its tool list from its CLI definitions, so the two
   cannot drift. The unsteady engine's `describe` command gives agents the same thing without a
   server.
4. **Coded losses** (RustGIS). Every approximation carries a code. The engines' named refusals
   already do this.
5. **Skills shipped with the tool** (RustGIS). Short task guides suit code-running agents.
6. **Attach to the open app** (RustGIS `mcp --attach`), with loopback only, a private token, visible
   status and an audit log.

## Not worth borrowing

- One MCP tool per command.
- Leaving file limits to the client. terrio's documentation says it does not sandbox its tools.
- A built-in chat assistant with its own model keys.

## What was decided

1. **Engines: no MCP.** `fast-unsteady` got `describe` (its solvers, options and exit codes as JSON)
   and `solve --progress` (JSON lines on standard error) instead. This GUI uses both. The other
   engines can follow the same pattern.
2. **`ras-commander-mcp`: keep it text-only.** A plan's supported-or-refused verdict is text and
   could fit, but it reads an HDF, so it would need a deliberate change to that contract.
3. **This GUI: five MCP tools on the open window.** That is live state no script can reach:
   `project_state`, `select_plan`, `start_run`, `run_status` and `view_map`. Access is off by default,
   runs are approved in the window, and the server is loopback only, with a token and an audit log.

Revisit the first point if people who use clients without a shell ask to run the engines.
