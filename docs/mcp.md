# Control VISCA cameras with MCP

Use `grafton-visca-mcp` for a standalone server or [embed the handler](#embed-in-a-rust-host)
in an existing Rust application. A client can choose a different camera on
every call. Multiple clients can share a camera. The server owns the mapping
from names to physical targets.

The default is **read-only over stdio**. With `--control`, a client can move
equipment, change settings and overwrite presets. Check the movement area
and keep an independent means of stopping the camera available.

## Rehearse without hardware

Run this from a checkout with Rust 1.98 or later. The process waits for MCP
messages on stdin. Connect a stdio client to it or use the client config below.

```sh
cargo run --no-default-features --features mcp,test-utils --bin grafton-visca-mcp -- --simulate --control
```

This creates a simulated PTZOptics G2 named `lectern`. The `mcp` feature
includes `runtime-tokio`. The simulator comes from `test-utils`. The server
ignores live camera environment defaults and refuses to combine `--simulate`
with any `--camera`. Use `--name` once per simulated camera.

For two independent cameras over Streamable HTTP, run

```sh
cargo run --no-default-features --features mcp-http,test-utils --bin grafton-visca-mcp -- \
  --simulate --name lectern --name wide --control --http 127.0.0.1:8078
```

Connect one or more clients to `http://127.0.0.1:8078/mcp`. A useful request is

> Check both camera profiles. On lectern only, read the zoom. If supported,
> move to position code 4096 and verify it. Leave wide alone. Tell me what
> you could verify.

### Try the calls

Each line below is the `params` object of a `tools/call` request. The
integration suite sends these calls through real MCP clients over both
transports. Inspect the results as you go.

```jsonl
{"name":"visca_cameras","arguments":{}}
{"name":"visca_capabilities","arguments":{"camera":"wide"}}
{"name":"visca_capabilities","arguments":{"camera":"lectern","noun":"zoom"}}
{"name":"visca_read","arguments":{"camera":"lectern","noun":"zoom","property":"position"}}
{"name":"visca_zoom","arguments":{"camera":"lectern","action":"set_position","position":4096}}
{"name":"visca_read","arguments":{"camera":"lectern","noun":"zoom","property":"position"}}
```

1. Listing and capability inspection perform no camera I/O. Check `access`,
   `nouns.zoom.properties.position.unit` and the range in
   `nouns.zoom.actions.set_position.arguments.position` on **lectern**.
   Proceed only if the action exists, the code is in range and the operator
   wants the move.
2. On a new simulator, the first inquiry returns `status: "fresh"` and
   `value: 0`. The write returns `status: "applied"`. The second inquiry
   returns `value: 4096` in `position_code` units. All three results identify
   `lectern` and `visca://cameras/lectern/zoom`.
3. Report the observed value and what remains unknown. The example verifies
   a register value on lectern. It sends no frames to wide and makes no claim
   about wide's physical state.

If asked to stop lectern, use the separate urgent tool.

```jsonl
{"name":"visca_stop_all","arguments":{"camera":"lectern"}}
```

The [simulator](../src/testing/camera_simulator.rs) models standard VISCA
replies and selected state changes, including direct zoom. Continuous drives,
relative moves and preset recall leave simulated positions unchanged. It does
not model physical motion, scene-driven autofocus or auto exposure, the Sony
BRC-300 5+4 position codec or the FR7 5+5 codec. A simulator run establishes
protocol behavior only.

### Launch from a stdio client

Build once with `cargo build --no-default-features --features mcp,test-utils --bin grafton-visca-mcp`.
For clients using an `mcpServers` launch configuration, substitute the absolute
path to the binary. Stdout carries only MCP traffic. Usage and diagnostics
go to stderr.

```json
{
  "mcpServers": {
    "studio": {
      "command": "/absolute/path/to/target/debug/grafton-visca-mcp",
      "args": ["--simulate", "--name", "lectern", "--name", "wide", "--control"]
    }
  }
}
```

## Connect cameras

Provide each live target explicitly. Start read-only and use `--help` to see
the built-in profile names. Replace these documentation addresses and device
paths with your own.

```sh
grafton-visca-mcp --camera lectern ptzoptics_g2 tcp 192.0.2.10 \
  --camera wide sony_fr7 udp 192.0.2.11
```

For IP use `--camera NAME PROFILE tcp|udp HOST[:PORT]`. The profile determines
the default port, camera ID and protocol envelope. A serial build also needs
`transport-serial-tokio`. Use `--camera NAME PROFILE serial DEVICE BAUD ID`,
one per address on a bus. Use one baud rate and distinct IDs from 1 to 7.

```sh
grafton-visca-mcp --camera lectern ptzoptics_g2 serial /dev/ttyUSB0 9600 1 \
  --camera wide ptzoptics_g2 serial /dev/ttyUSB0 9600 2
```

The server checks names, registrations and transport compatibility before
serving. It opens a managed connection on first live use. `unconnected`
means no connection has been attempted. `online` means a session is open.
`offline` means an attempt failed or a session became unusable. None of
these is a power inquiry or a guarantee of reachability. The next live
request can reconnect a managed session. A reconnect invalidates operation
references and approvals on that connection.

Each IP endpoint or serial bus has its own owner for connection management,
pacing, command sockets, target addressing, retries and reply attribution.
A slow camera can delay others on its bus. Independent connections continue
serving. Avoid configuring aliases for the same equipment.

## Choose a target and inspect its contract

Names are case-sensitive and contain 1–64 ASCII letters, digits, underscores
or hyphens. A server configured with one camera lets you omit `camera`.
With several configured, supply it on **every** scoped call and prompt,
including STOP, even if the caller can see only one camera. Selection ends
with the call. The server never broadcasts a request or substitutes a
different target.

Call `tools/list` and follow cursors. Tools include JSON input and output
schemas, input examples and annotations. The number of tool names stays
bounded as cameras are added. The caller's access and the selected profile
determine which variants are available. Use the structured result in
`structuredContent` or parse the first text block as JSON. A full mount
also returns resource links for scoped results. Tools alone suffice for the
entire example above.

| Tool | Use |
| --- | --- |
| `visca_cameras` | List visible names, profile IDs, models, access, target IDs, connection status and capability URIs. Pass `{}`. |
| `visca_capabilities` | Inspect one camera's profile facts, mount, motion support, properties, actions and required arguments. |
| `visca_read` | Pass `noun`, `property` and any required selectors such as `preset` or `domain`. |
| `visca_<noun>` | Pass `action` and its named arguments. Check the specific action's confirmation and completion contract. |
| `visca_motion` | Use `is_moving` or `wait_until_idle` to observe supported axes. |
| `visca_wait` | Continue observing an operation by its returned `operation` string. |
| `visca_cancel` | Ask the owner to cancel a referenced operation and inspect the outcome. |
| `visca_stop_all` | Request an urgent halt on the selected camera. Check each axis. |

The control groups are `power`, `zoom`, `system`, `pan_tilt`, `focus`,
`presets`, `exposure`, `white_balance`, `image`, `tally`, `nd_filter`,
`motion_sync`, `menu` and `streaming`. The shared Rust noun table supplies the
inquiries and commands. The three motion methods use `visca_motion` and
`visca_stop_all`. All public noun methods are covered. Unsupported rows are
omitted. Raw protocol submission, session management and tuning remain host
operations.

To keep a report small, pass a `noun` such as `zoom` to `visca_capabilities`.
This limits `nouns` to the chosen group and keeps profile and motion facts.
Omit `noun` for the full inventory, also available at the capabilities URI.
Look under `nouns.<noun>` for each control group. Every visible group has
a `uri`, a `properties` map and an `actions` map. An empty map means no such
entries are available to the caller. Each entry lists argument schemas and
the names of required arguments. Read the property `schema`, `unit` and
`source` and inspect the action's `completion`, `axes` and `confirmation`.
A property `x` normally pairs with `set_x` and a field `x`. For example,
`focus.near_limit` uses `action: "set_near_limit"` and a `near_limit` code.
Commands such as `home`, `recall` and `stop` are actions in their own right.
Discovery uses the actual registered profile, including custom profiles.
An inquiry can report values outside the writable range. For example,
`image.picture_effect` preserves an unrecognized code as `{"unknown":7}`.
Only use it with `set_picture_effect` if the action lists that exact value.
The `motion` group lists `observable_axes`, `settlement_axes` and
`stop_axes` separately. Continuous drives appear only when their matching
STOP is available. Recheck the selected name even if a different camera
accepted the request.

### Values and defaults

Use exact `snake_case` names. Omit unused fields. Unknown fields, extra
action-specific arguments and explicit `null` inputs are rejected, including
inside objects. Pass numeric codes as JSON numbers. Prompt arguments are
strings, as required by the prompt interface.

| Value | Representation |
| --- | --- |
| Zoom or focus position | Integer `position_code` in the selected range. 4096 is an example code and has no universal optical meaning. |
| Normalized zoom | Number from 0 to 1 with a required `domain`. Use `optical` or, only if offered, `optical_plus_digital`. Pair `normalized` with `set_normalized` and the field `normalized`. |
| Pan and tilt | `{"pan":10,"tilt":-5}` in degrees, in the registered coordinate system. Relative motion uses `offset`. Limits account for the selected mount. |
| Drive and positioning speeds | Choose a supported `level` such as `{"level":"medium"}` or `exact` codes such as `{"exact":{"pan":8,"tilt":6}}`. Inspect the schema for a scalar or paired speed. |
| Preset | Zero-based slot within the camera's range. Indexed reads return the supplied selectors in `arguments`. |
| Durations | Whole milliseconds. This includes `separate_duration`, whose schema specifies its step size. |
| White balance temperature | Kelvin. Modes, steps, gains, shutter codes and other camera-specific values follow their individual schemas, including excluded codes. |

An inquiry returns `source: "inquiry"`, `status: "fresh"` and a `value`.
For write-only state the shared `StateCache` reports `source: "state_cache"`
and either `last_applied` with a value or `unknown` without one. A last
applied write cannot verify current physical state. The `image.mirror`
boolean is derived from the horizontal component of the combined flip mode.
The `pan_tilt.limit` cache represents the last corner update. Set it with
`limit` containing `corner` and `position`. Use `clear_limit` with `corner`
to clear it. In a returned update, a null position means that corner was
cleared.

## Motion, evidence and recovery

For actions exposing `wait`, choose how long to observe the owner's operation.

| `wait` | What the client can conclude |
| --- | --- |
| `admitted` | The owner accepted the request. Omit `timeout_ms`. |
| `applied` (default) | Protocol application was confirmed. Motion may continue. |
| `settled` | A targeted operation produced profile completion evidence or stable position samples. Check `settlement.evidence` and verify the requested endpoint separately. |

`timeout_ms` defaults to 5000 and accepts 1 through 60000 when offered.
It bounds observation. It does not replace camera protocol deadlines. A
client progress token enables progress messages during observation.
`ack_observed` means the server observed a matching VISCA ACK. An ACK alone
cannot establish application. A false `ack_observed` or `applied` flag means
that evidence was unavailable at the time of the result.

Keep the opaque `operation` string for follow-up. Pass it with the same
camera to `visca_wait`, optionally selecting `applied` or `settled` and a
new timeout. The UUID in a schema example is a placeholder. References last
up to 120 seconds, with at most 256 retained per camera. They are bound to
the camera, connection generation and caller scope. An expired reference
requires reconciliation. Never submit another write just to resume waiting.

Cancelling an MCP request ends that observation. To request cancellation of a
tracked operation use `visca_cancel`. The result distinguishes `cancelled`
from `completed`. Concurrent observers receive `observation_interrupted`
when a cancellation request interrupts their wait. Check the cancellation
result or observe the same operation again before deciding what to do.
Queued work may be cancelled locally. Protocol cancellation
after transmission depends on the profile and command socket. Neither
outcome establishes rest.

Continuous drives require `duration_ms` from 1 through 10000. This includes
`focus.push_auto_focus_press` and `menu.navigate` when available. Menu
navigation can move the camera if the on-screen menu is closed.

The duration starts when the server queues the drive. The session owner
checks the deadline before admission and each write. It holds the matching
STOP or release and sends it on expiry, abandonment, uncertain drive
failure or orderly shutdown. A drive that never reached the camera reports
`stop_reason: "not_started"` and leaves earlier drives alone.

A later move or STOP on the same camera and axis takes over only after
confirmed application. This includes commands from the embedding host.
A rejection or queued cancellation leaves the original deadline in place.
An ACK alone leaves the later move uncertain. If the deadline arrives
first, the owner sends STOP and reports `replacement_unconfirmed: true`.
Check position and motion before issuing another move.

The server uses the owner's urgent halt path even under normal queue
pressure. `visca_stop_all` bypasses confirmation. Read each of `pan_tilt`,
`zoom` and `focus` in `halt_report`, including unsupported axes and any
individual failures. A timed drive reports `not_requested` on other axes.
If the drive reply was lost but STOP succeeded, `unconfirmed` means the
server cannot establish drive application. `rest: "unverified"` still
applies after an applied STOP.
A lost connection or process crash can prevent delivery.

Use `visca_motion` with `action: "is_moving"` and optional `window_ms`
(default 100) or `action: "wait_until_idle"` with optional `interval_ms`
(default 100) and `timeout_ms`. Each accepts 1 through 60000 ms. Specify
a nonempty array of distinct supported `axes` to narrow observation.
Omitting it selects available movement axes, falling back to available
position inquiries. Sampling can miss motion outside its observation window.

For a tool failure, inspect `isError`, `next_action`, `error.kind`,
`error.recovery`, `error.requires_new_session` and, when available,
`error.stage` and `error.certainty`. A partial halt reports errors per axis.

- `wait_again` means keep observing the same live request after an
  observation timeout.
- `reconcile` means inspect the camera before deciding what to do.
- `reopen_session` means the old owner can no longer serve the request.
  Check state after reconnecting.
- `abandon` means stop retrying. In particular a superseded move may have
  been deliberately replaced or halted.
- Only `resubmit` permits a fresh submission after `retry_after_ms`.
  Protocol retries remain the owner's responsibility.

See [observability and recovery](observability_and_recovery.md) for the
underlying Rust contracts.

## Resources, subscriptions and prompts

Use `resources/list` or the `visca://cameras/{camera}/{noun}` template.
`visca://cameras/lectern/capabilities` returns the same capability report as
the tool. In `visca://cameras/lectern/zoom`, look under
`properties.position` for the same reading structure as `visca_read`.

A snapshot reads parameter-free properties and state cache entries. It
never guesses an index or zoom domain and never polls raw extensions.
Entries marked `explicit_only` point back to `visca_read`. A failed refresh can
leave a `stale` value from the same session or an `unknown` entry. A
missing or unsupported property is not evidence of a zero or false value.
Always use a fresh inquiry when verifying a write.

Use `resources/subscribe` on a session-based client or
`subscriptions/listen` on a request-scoped client. A resource-updated
notification tells you which URI to read again. Subscribers to a URI
share a poller and a timestamped sample. The poller observes the profile's
inquiry spacing, refreshes on relevant changes and recovers from diagnostic
gaps. A slow reader can skip intermediate states. The last listener leaving
releases the poller. Subscribe to `visca://cameras/lectern/diagnostics` for
bounded session events. After a gap, read current state again.

Both prompts are read-only. Use `visca_preflight` for a property check.
Supply both `noun` and `property` or omit both to prefer zoom position,
falling back to an available automatic property. Use `visca_shot_plan`
for a zoom plan, optionally passing a decimal `position` string. Completions
use the supplied camera and noun context. Enable `--workflow-skill` to offer
the optional `visca-workflow` skill and `skill://visca-workflow/SKILL.md`.

## Access and confirmation

A standalone server has no built-in user authentication. Restrict access
to the stdio process or the local HTTP listener. HTTP binds only to a
loopback address, checks the host and rejects browser Origin headers.
Any local process able to reach that listener can exercise its configured
access. Avoid exposing it through a tunnel or reverse proxy without a
trusted host enforcing authentication and authorization.

- The default read-only mode permits discovery and observation. Add
  `--control` to allow typed writes, STOP and operation management.
- Confirmation defaults to `--confirm none`. Use `--confirm persistent`
  for preset store, preset clear and saving settings, or `--confirm all`
  for every write except STOP and release. An authorized STOP stays
  available during a pending confirmation.
- A protected write needs a client supporting MCP form elicitation.
  Inspect the camera, action and arguments before accepting and checking
  `approve`. Session-based clients answer the form directly. Request-scoped
  clients continue the same call with the returned request state and input
  response. The form expires in 30 seconds. Missing, declined, expired,
  replayed or changed responses cannot authorize a write.
- A session-based operation reference is scoped to its MCP peer.
  Request-scoped clients without an authenticated host identity use
  short-lived bearer references. Treat operation references and pending
  form state as private. Use the host hooks below for multiple trust domains.

## Embed in a Rust host

Enable `mcp` on `grafton-visca`. Use a compatible `rmcp` 3.x dependency
(starting at 3.13) and a Tokio runtime. The server implements
`rmcp::ServerHandler`. Its clones share the same registrations, operations
and polling. Build one server for the fleet and clone it per connection.

```rust
use grafton_visca::{
    mcp::{Access, Confirmation, ViscaServer},
    profiles::{AnyProfile, PtzOpticsG2},
    r#async::Camera,
};

pub fn studio(
    lectern: &Camera<PtzOpticsG2>,
    wide: &Camera<AnyProfile>,
) -> grafton_visca::Result<ViscaServer> {
    ViscaServer::builder()
        .camera("lectern", lectern)
        .camera("wide", wide)
        .access(Access::Control)
        .authorize(|_ctx, camera| match camera {
            "lectern" => Access::Control,
            "wide" => Access::ReadOnly,
            _ => Access::Hidden,
        })
        .confirmation(Confirmation::Persistent)
        .build()
}
```

`camera` retains the existing typed or erased view. The embedding host
continues to own and close its sessions. For managed connections, use
`connection(config, [("lectern", id)])` with a validated `SessionConfig`
and an `IndividualCameraId` for every registration. Register a serial bus
once, with all of its names. A host can use its own `ProfileSpec`.

Choose one integration per host.

| Integration | Rust API |
| --- | --- |
| Standalone handler | Serve a clone with `rmcp::ServiceExt`. For loopback HTTP enable `mcp-http` and await `server.serve_http(listener, shutdown)`. |
| Existing handler | Serve `server.mount(host)` to retain the host identity, capabilities, pages and other routes. |
| Existing `rmcp` router | Serve `server.mount_router(router)` for the complete interface. |
| Selected routes only | Use `router.tool_router.merge(server.tool_router())` or `router.prompt_router.merge(server.prompt_router())`. These routes omit resource-link content. |

Reserve the documented names and URI namespaces. Use `authorize` to
restrict the server access ceiling per request and camera. Return
`Access::Hidden` to hide a camera from discovery and direct calls. Read
identity from trusted request context. Use `principal` to bind operations
and approvals to that identity across HTTP requests. Neither hook
authenticates the caller by itself. With dynamic authorization, use a
full mount or construct `tool_router_for(&ctx)` and
`prompt_router_for(&ctx)` per request. The context-free routers withhold
camera routes in this case.

Raw extensions are off by default. A host can opt in to a reviewed,
fixed inquiry with `raw_inquiry(camera, property, frame)`. It appears as
a `raw` property for control peers. The host must verify the frame is
safe for its target. A peer cannot supply wire bytes, an address, an
endpoint or a decoder.

On orderly shutdown, stop accepting clients, await `server.shutdown()`
while Tokio is running, then close host-owned sessions. Shutdown drains
outstanding drive safeguards and closes managed sessions. Handle any
shutdown error as possible unresolved motion. Dropping the last handle
or closing a session alone gives no assurance of rest.

## Compatibility

The MCP features are an additive change in the 2.x line. Existing Rust
signatures and the default blocking feature remain unchanged. The shared
motion owner now treats Sony push autofocus release as a focus STOP, so
`stop_all()` can release a held button across both native facades and MCP.
Public paths under `grafton_visca::mcp` and the exposed `rmcp` types are
part of the Rust compatibility surface. An incompatible SDK change requires a
compatibility layer or a major release.

Tool and prompt names, argument and result semantics, units, resource
URIs, CLI flags and defaults are client contracts too. Renaming an entry,
removing a supported field, requiring a previously optional field or
changing units needs a migration and a breaking release. Clients should
tolerate additional output fields and discover available tools, actions
and ranges for each camera. The exact set depends on profile, access and
server configuration.
