# grok-dbg

A reusable, local-only debug TCP socket and MCP server for emulators. The crate
does not depend on an emulator, CPU architecture, window system, or graphics API.

The frontend owns the machine. Both transports send the same named commands
through a bounded queue; the frontend dispatches them on its owning thread using
its existing debugger and machine-management APIs.

## Apple II startup

Run:

```sh
cargo run -p grok-apple2 -- --debug-socket --debug-mcp
```

Default endpoints:

- Debug socket: `127.0.0.1:6503`
- MCP Streamable HTTP: `http://127.0.0.1:6502/mcp`

Either flag can be used alone or with an explicit loopback address, for example
`--debug-mcp 127.0.0.1:7000`. Port `0` chooses an available port. Actual addresses
are printed to stderr. Remote access is off by default.
The toolbar indicates when it is enabled and provides a stop button. Closing the
frontend stops both transports.

No password, token, or authentication header is needed. Anyone able to reach
the loopback endpoint can control the emulator while the server is enabled.
For VS Code Copilot, use
the native Copilot configuration (`~/.copilot/mcp-config.json`, or
`$COPILOT_HOME/mcp-config.json`). Merge this entry into any existing
`mcpServers` object:

```json
{
  "mcpServers": {
    "grok-apple2": {
      "type": "http",
      "url": "http://127.0.0.1:6502/mcp",
      "tools": ["*"]
    }
  }
}
```

Alternatively, use **MCP: Add Server**, choose HTTP, enter
`http://127.0.0.1:6502/mcp`, and select **Global > Copilot Global**.
No environment variables or authentication setup are required.

The older editor-managed `servers` format is different;
see the [VS Code configuration reference](https://code.visualstudio.com/docs/agents/reference/mcp-configuration).
Browser-origin requests are rejected; there is no CORS/browser access.
The MCP SDK handles protocol discovery, initialization, and version compatibility.

## Commands

Use MCP `tools/list`, or the socket's `commands` command, to obtain argument
schemas. Start with `machine_describe` to discover the adapter's capabilities.
Names consistently use `<resource>_<action>`. Writable state has explicit
read/write pairs; control operations have their own named commands rather than
an `action` argument or a generic edit envelope.

| Command | Purpose |
| --- | --- |
| `machine_describe` | Configuration, slots/media, firmware roles, memory spaces, capabilities |
| `machine_inspect` | Combined snapshot: registers, flags, CPU phase, bus, counters, breakpoints, input |
| `machine_reset`, `machine_power_cycle` | CPU reset or cold boot |
| `execution_pause`, `execution_resume` | Pause or resume execution |
| `execution_step` | Cycle, instruction, scanline, frame, HBL, or VBL step |
| `cpu_read`, `cpu_write` | Read CPU state or patch registers/individual flags |
| `bus_read`, `bus_write` | Read or patch bus values/signals without clocking I/O |
| `breakpoint_list` | List addresses and enabled states |
| `breakpoint_add`, `breakpoint_remove` | Add or remove an execution breakpoint |
| `breakpoint_enable`, `breakpoint_disable` | Enable or disable an existing breakpoint |
| `memory_read` | Side-effect-free mapped/physical reads; unavailable bytes are null |
| `memory_write` | Paused byte-array writes to mapped/physical memory without clocking I/O |
| `code_disassemble` | CPU-mapped instruction decoding |
| `binary_load` | Load a base64 raw or DOS 3.3 binary into main RAM |
| `firmware_load` | Replace a firmware role and power cycle |
| `peripheral_list` | List slots, cards, and media |
| `peripheral_insert`, `peripheral_remove` | Insert/replace or remove a card; insertion can configure SSC DIP switches |
| `media_insert` | Insert a base64 DSK/PO image into drive 1 |
| `input_type`, `input_press`, `input_clear` | Schedule text/key input or clear undelivered input |
| `video_read` | Mode switches, raster timing, blanking, next fetch |
| `display_capture` | Native PNG image plus capture-state metadata |
| `display_read_text` | Active text rows with inverse/flashing attributes |

Addresses and values are decimal JSON integers. Firmware, binaries, and disk
images are supplied as base64 data; the remote API never accepts host file paths.
MCP captures include image content, not just a filename or a base64 text dump.
Use `peripheral_insert` with a card kind to insert or replace a card, and
`peripheral_remove` with just a slot number to remove one.

Example `execution_pause` arguments:

```json
{}
```

`memory_read`:

```json
{"space": "mapped", "address": 2048, "count": 32}
```

`cpu_write`:

```json
{"a": 42, "flags": {"c": true}}
```

`memory_write`:

```json
{"space": "ram", "address": 2048, "bytes": [169, 42, 133, 16]}
```

`peripheral_insert`:

```json
{"slot": 6, "kind": "disk2"}
```

`peripheral_remove`:

```json
{"slot": 6}
```

`input_type`:

```json
{"text": "PRINT 42\n"}
```

### Execution and persistence

- Steps require pause and are **asynchronous**. A successful response with
  `accepted: true` means the step started, not that it finished. Poll
  `machine_inspect` until execution is paused and inspect the stop reason.
  Breakpoints can interrupt a step; `execution_pause` cancels a stalled step.
- Reads and captures never advance emulation. Mid-frame captures can be partial.
- Edits, binary loading, firmware replacement, and peripheral/media changes
  require pause. PC editing additionally requires an instruction boundary.
- `cpu_write` and `bus_write` are sparse patches: omitted fields stay unchanged,
  and empty patches are rejected. Their replies have the same shape as the
  corresponding read. CPU writes may specify the full `p` status byte or
  individual `flags`, not both.
- `memory_read` uses `space`, `address`, and `count`; `memory_write` uses the
  same space/address with a nonempty `bytes` array. Neither range may wrap.
  Physical write ranges are validated before any changes. Mapped ranges can
  cross unsupported addresses: failures return an error with
  `details.bytes_written` and `details.failed_address`, and earlier writes
  remain applied. Writes never execute bus transactions or advance time.
- Binary loading does not reset, change PC, or resume.
- Power cycling clears volatile machine state but retains configured firmware,
  cards, and inserted disk images. Firmware replacement performs a power cycle.
  Responses include a generation number that changes whenever the machine is
  rebuilt. CPU reset retains RAM and execution totals, as in the local debugger.
- Text/key input queues while paused and only delivers when the machine advances.
  Delivery waits for consumption of the previous keyboard latch. CRLF/LF become
  Apple II Return; unsupported characters reject the whole request. Reset, power
  cycle, or stopping remote access clears undelivered input.
- Mutations from both clients and the local UI affect the same machine. There is
  no exclusive remote-control lease or atomic multi-command transaction.
- A frontend binary-loading dialog temporarily makes remote commands return
  `busy`. Native file dialogs can block the frontend until dismissed.

### Current Apple II limitations

- Remote media insertion supports exactly 143360-byte, 35-track DSK/PO images.
  The existing core's unchecked WOZ parser and missing eject API are unchanged:
  WOZ and true disk eject are not advertised. Removing a card also removes its
  disk. Disk writes and a second drive are not added by this server.
- Remote SSC insertion is Unix-only, creates an unprivileged PTY, and does not run
  the local UI's `sudo` symlink setup. Other platforms reject remote SSC insertion.
  Remote power cycling reopens an already configured serial source without
  privileged setup or fallback to a different source.
- Screen text interprets standard Apple II character codes; it is not OCR and
  may not match a custom character ROM. Graphics-only output requires capture.
- Game controllers, watchpoints, save states, tracing, and rewind are not added.
- Requests are serialized at dispatch, not at an instruction boundary unless
  that command specifically requires one. The two transports do not make a
  sequence of reads atomic; a capture includes its own CPU snapshot.

## Debug socket protocol

Protocol version 1 uses one UTF-8 JSON object per line. Each request carries an
unsigned integer ID:

```json
{"version":1,"id":1,"command":{"name":"machine_inspect","arguments":{}}}
```

Success:

```json
{"version":1,"id":1,"result":{"data":{"snapshot":{},"queued_keys":0,"generation":0}}}
```

The snapshot above is abbreviated. Captures additionally have
`result.image = {"mime_type":"image/png","data":"<base64>"}`.

Failure:

```json
{"version":1,"id":1,"error":{"code":"requires_pause","message":"Pause execution before changing machine state"}}
```

Use command name `commands` with empty arguments for discovery. A malformed
envelope returns an error with `id: null`; oversized or unterminated messages
close the connection. Requests must include a newline. Idle connections close
after 60 seconds.

## Embedding in another emulator

1. Define typed argument structs with Serde and Schemars.
2. Register `CommandSpec::new::<Arguments>(name, description, read_only)`.
3. Call `bridge(specs, wake_frontend)` and `Server::start(config, client)`.
4. On the machine's owning thread, drain `host.try_recv()` and call
   `request.dispatch(|command| /* your existing control API */)`.
5. Keep draining while paused. The wake callback must schedule frontend work.
6. Drop the server and host to stop accepting and dispatching commands.

The core does not need to be `Send`, `Sync`, or aware of this crate. Command
arguments/results are owned JSON, with optional image content in replies.
Command names and object-shaped argument schemas are validated at startup.

The queue holds at most 32 requests; socket connections are limited to 16.
Request envelopes/bodies are limited to 2 MiB. A frontend response timeout is
10 seconds. Cancelled or expired queued requests are skipped before dispatch;
an already dispatched mutation is not rolled back. After a timeout, inspect
machine state before retrying a mutation. Both transports only bind to loopback
addresses and deliberately do not authenticate clients. These limits are not a sandbox for
the emulator or a replacement for careful adapter validation.
