# Control VISCA cameras with MCP

Use `grafton-visca-mcp` for a standalone server or [embed the handler](#embed-in-a-rust-host)
in an existing Rust application. A client can choose a different camera on
every call. Multiple clients can share a camera. The server owns the mapping
from names to physical targets.

The default is **read-only over stdio**. With `--control`, a client can move
equipment, change settings and overwrite presets. Check the movement area
and keep an independent means of stopping the camera available.

## Install the server

This guide describes `grafton-visca-mcp` 2.2.0. Use Rust 1.98 or later.
To try the local checkout before publication, run the source commands in
[Rehearse without hardware](#rehearse-without-hardware). Once 2.2.0 is
available on crates.io, install the server with stdio, loopback HTTP and
the simulator enabled.

```sh
cargo install grafton-visca --version 2.2.0 --locked --no-default-features --features mcp-http,test-utils --bin grafton-visca-mcp
grafton-visca-mcp --version
```

For a stdio server without HTTP or simulation, use `--features mcp`.
Run `grafton-visca-mcp --help` to list the available options.

## Rehearse without hardware

Run `grafton-visca-mcp --simulate --control` after installation. The process
waits for MCP messages on stdin. Connect a stdio client to it or use the
client config below. From a source checkout, run the equivalent command.

```sh
cargo run --no-default-features --features mcp,test-utils --bin grafton-visca-mcp -- --simulate --control
```

This creates a simulated PTZOptics G2 named `lectern`. The `mcp` feature
includes `runtime-tokio`. The simulator comes from `test-utils`. The server
ignores live camera environment defaults and refuses to combine `--simulate`
with any `--camera`. Use `--name` once per simulated camera.

For two independent cameras over Streamable HTTP, run
`grafton-visca-mcp --simulate --name lectern --name wide --control --http 127.0.0.1:8078`.
The checkout equivalent is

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
{"name":"visca_capabilities","arguments":{"camera":"lectern","group":"zoom","action":"set_position"}}
{"name":"visca_capabilities","arguments":{"camera":"lectern","group":"zoom","property":"position"}}
{"name":"visca_read","arguments":{"camera":"lectern","group":"zoom","property":"position"}}
{"name":"visca_set_zoom","arguments":{"camera":"lectern","position":4096}}
{"name":"visca_read","arguments":{"camera":"lectern","group":"zoom","property":"position"}}
```

1. The first four calls use the local registry. Check `access` and look up
   `actions.set_position.input_schema.properties.position` in the third
   reply. On this camera, it accepts codes from 0 through 16384. The fourth
   reply describes the inquiry under `properties.position`. Proceed only
   if the requested action is available and the position is in range.
2. The first live inquiry on a new simulator returns `status: "fresh"`
   and `value: 0`. The write returns `status: "applied"` and
   `requested: {"position":4096}`. Its `next_call` is the final inquiry
   shown above. The fresh result is `value: 4096` in `position_code` units.
   These three results identify `lectern` and `visca://cameras/lectern/zoom`.
3. A useful report would be “I requested zoom code 4096 on lectern and a
   fresh inquiry returned 4096. I haven't verified physical rest or framing.
   I checked wide's configured profile without contacting it.”

If asked to stop lectern, use the separate urgent tool.

```jsonl
{"name":"visca_stop_all","arguments":{"camera":"lectern"}}
```

The [simulator](../src/testing/camera_simulator.rs) answers the G2 profile's
inquiries and models selected state changes, including direct zoom. It
stores red and blue tuning separately from manual gain. On PTZOptics
cameras, tuning affects Auto, One Push and VAR (color temperature) white
balance. Gain affects Manual white balance.

Continuous drives, relative moves and preset recall leave simulated
positions unchanged. The simulator does not model physical motion,
scene-driven autofocus or auto exposure, the Sony BRC-300 5+4 position
codec or the FR7 5+5 codec. A simulator run establishes protocol behavior
only.

### Launch from a stdio client

Use the installed server or build it from a checkout with
`cargo build --no-default-features --features mcp,test-utils --bin grafton-visca-mcp`.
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

Call `tools/list` and follow each `nextCursor` until it is absent. A standalone
server starts with discovery, reads, observation, urgent STOP and direct zoom
when available. An embedded host may list its own tools first. Adding cameras
extends the input schemas without creating camera-specific tool names.

Each tool has a title, description, annotations, input and output schemas,
and an example. Read the result from `structuredContent` or parse the first
text block as JSON. A full mount also returns a resource link for a scoped
result. The workflow above works with tools alone.

### Find one action

1. Call `visca_cameras` with `{}`. Select a visible `camera` by name. Check
   its `profile`, `model`, numeric VISCA `target`, `access` and connection
   `status`. Discovery uses the registered profile, including custom profiles.
2. Call `visca_capabilities` with just `camera` for the compact index.
   Each entry in `groups` has a resource `uri`, a list of readable `properties`
   and an `actions` map from the action to its actual tool name. For example,
   `groups.zoom.actions.set_position` is `visca_set_zoom` on a controllable
   G2. An absent action is unavailable to this caller on this camera.
3. Add `group` to see that group's details. Add either `action` or `property`
   to inspect just one entry. The response has `group`, `actions` and
   `properties` at the top level. Each entry includes a complete `example`
   with the tool's `name` and `arguments`. Use its `input_schema` to check
   required fields, types, units, ranges, excluded values and combinations.
   The index and focused schemas use the same access policy as execution.
4. For a property, inspect its returned value `schema`, `unit` and `source`.
   For a command, inspect `axes`, `confirmation`, `completion` and
   `verification`. Use the tool and arguments in the example. The discovery
   filter `action` is a call argument only when the tool asks for it.

Use `include_profile: true` on a capability lookup for the hardware inventory,
mount and envelope in `profile_info`. A resource client can read `profile_uri`
instead. No camera connection is needed for either lookup.

### Choose the right tool

| Intent | Tool and arguments besides `camera` |
| --- | --- |
| Read a property | `visca_read` with `group`, `property` and any selectors such as `preset` or `domain`. |
| Set zoom or focus | `visca_set_zoom` or `visca_set_focus` with `position`. For a fraction of a zoom range use `visca_set_zoom_normalized` with `normalized` and `domain`. |
| Aim the camera | `visca_set_pan_tilt` with `position` and `speed`, or `visca_offset_pan_tilt` with `offset` and `speed`. Repeating an offset moves again. |
| Drive the lens | `visca_drive_zoom` with direction `in` or `out`, or `visca_drive_focus` with `near` or `far`. Pass `duration_ms` and optionally `speed` where supported. `visca_drive_zoom_high_resolution` takes an exact speed code. |
| Drive or hold a control | `visca_drive_pan_tilt` takes `direction`, `speed` and `duration_ms`. `visca_hold_auto_focus` takes `duration_ms`. `visca_navigate_menu` takes `direction` and `duration_ms`. |
| Recall, store or delete a shot | `visca_recall_preset`, `visca_store_preset` or `visca_clear_preset` with `preset`. Storing may overwrite a shot. |
| Save settings | `visca_save_settings`. An inquiry cannot establish persistence. |
| Adjust related settings | Use the listed group tool with `action` and its named arguments. For example, `visca_focus` with `set_near_limit` takes a `near_limit` code. |
| Observe or cancel | `visca_motion` samples positions. `visca_wait` and `visca_cancel` refer to one returned `operation`. |
| Stop motion urgently | `visca_stop_all`. Check each axis and assess rest separately. |

The Rust control table covers `power`, `zoom`, `system`, `pan_tilt`, `focus`,
`presets`, `exposure`, `white_balance`, `image`, `tally`, `nd_filter`,
`motion_sync`, `menu` and `streaming`. All public control methods are
accounted for. Standard and variable drives share a tool. An available
high-resolution drive has its own speed domain. Continuous drives require
a matching STOP or release. The `motion` report lists `observable_axes`,
`settlement_axes` and `stop_axes` separately. Raw protocol submission,
session management and tuning remain host operations.

### Values and defaults

Use exact `snake_case` names. Omit unused fields. Unknown fields, extra
action-specific arguments and explicit `null` inputs are rejected, including
inside objects. Pass numeric codes as JSON numbers. Tool input schemas
identify physical units with `x-unit`. A value without a physical unit,
including a mode or boolean, uses the representation in its schema.
Prompt arguments are strings.

| Value | Representation |
| --- | --- |
| Zoom or focus position | Integer `position_code` in the selected range. 4096 is an example code and has no universal optical meaning. |
| Normalized zoom | Number from 0 to 1 with a required `domain`. Use `optical` or, only if offered, `optical_plus_digital`. Read the `normalized` property with the same domain. |
| Pan and tilt | `{"pan":10,"tilt":-5}` in degrees, in the registered coordinate system. Relative motion uses `offset`. Limits account for the selected mount. |
| Drive and positioning speeds | Choose a supported `level` such as `{"level":"medium"}` or `exact` codes such as `{"exact":{"pan":8,"tilt":6}}`. Omit an optional speed for standard speed. Zero in a zoom speed domain means the slowest drive. Use STOP to halt. |
| Preset | Zero-based slot within the camera's range. Indexed reads return the supplied selectors in `arguments`. |
| Durations | Whole milliseconds. This includes `separate_duration`, whose schema specifies its step size. |
| White balance temperature | Kelvin. Modes, steps, gains, shutter codes and other camera-specific values follow their individual schemas, including excluded codes. |

Use the `pan_tilt` group's `set_position` schema for absolute targets and
its `offset` schema for relative moves. Each axis uses the selected
profile's scale and endpoint rounding. For example, the [G2 profiles](camera_profile_support.md#ptzoptics-g2-pan-and-tilt-calibration)
accept 172° pan, while 90° tilt exceeds their range. A relative move
can span the full travel between endpoints. Check the starting position
before moving and verify the result with a fresh inquiry.

A successful inquiry returns `source: "inquiry"`, `status: "fresh"` and
a `value`. A readable code can be outside the camera's writable range.
For example, a G2 zoom decoder can return 24576 while the setter accepts
at most 16384. An unrecognized picture effect can be `{"unknown":7}`.
A `write_warning` preserves the reading and explains the write constraint.
Check the action's schema before using any reading as a target.

For write-only state the shared `StateCache` reports `source: "state_cache"`
and either `last_applied` with a value or `unknown` without one. A last
applied write cannot verify current physical state. The `image.mirror`
boolean is derived from the horizontal component of the combined flip mode.
The `pan_tilt.limit` cache represents the last corner update. Set it with
`limit` containing `corner` and `position`. Use `clear_limit` with `corner`
to clear it. In a returned update, a null position means that corner was
cleared.

## Motion, evidence and recovery

Command results identify the `group`, `action` and `requested` values.
Check the evidence before deciding what to do next. A `next_call` is a
read-only `tools/call` params object, including the original camera name.
The `verification` entry explains the source of the evidence. Use its
`call` for a fresh inquiry, cache check or position samples when available.
A source of `unavailable` means the effect cannot be verified by inquiry.

For actions exposing `wait`, choose the evidence to observe.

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

On `admitted` or `observation_timeout`, follow `next_call` to observe the
same operation with `visca_wait`. Check `expires_in_ms` before resuming.
For example, a settled wait that times out returns the original camera,
operation and `wait: "settled"` in the follow-up. This call sends no new move.
If the camera supports settlement for some moves but this operation only
reports application, the error offers `wait: "applied"` on the same receipt.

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
`visca_hold_auto_focus` and `visca_navigate_menu` when available. Menu
navigation can move the camera if the on-screen menu is closed.

The duration starts when the server queues the drive. The session owner
checks the deadline before admission and each write. It holds the matching
STOP or release and sends it on expiry, abandonment, uncertain drive
failure or orderly shutdown. A drive that never reached the camera reports
`stop_reason: "not_started"` and leaves earlier drives alone.

A later move or matching STOP on the same camera and axis takes over only
after confirmed application. This includes commands from the embedding
host. Standard and high-resolution zoom have distinct STOPs. An unrelated STOP,
rejection or queued cancellation leaves the original deadline in place.
An ACK alone leaves the later move uncertain. If the deadline arrives
first, the owner sends STOP and reports `replacement_unconfirmed: true`.
Check position and motion before issuing another move.

The FR7 Push AF button is independent of lens movement. A preset recall,
focus move or manual STOP leaves button release due. A manual drive keeps
its own STOP. Only a confirmed release can supersede the hold, including
when `visca_stop_all` sends that release. The owner rejects a second
press on the same target until release is confirmed. After a failed
release, check the camera and use `visca_focus` with action
`push_auto_focus_release` for explicit recovery.

The server uses the owner's urgent halt path even under normal queue
pressure. `visca_stop_all` bypasses confirmation. Read each of `pan_tilt`,
`zoom` and `focus` in `halt_report`, including unsupported axes and any
individual failures. A held button and a manual drive require **both**
actions in one halt. `focus` summarizes them. Check `focus_stop` and
`push_auto_focus_release` separately to see which failed. Either failure
produces `partial_failure`. An idle supported action that was skipped has
status `not_requested`. A timed drive names the planned action in `cleanup`,
including the zoom family, even if superseded or never started. Its
`halt_report`, when present, reports `not_requested` on other actions.
If the drive reply was lost but STOP succeeded, `unconfirmed` means the
server cannot establish drive application. `rest: "unverified"` still
applies after an applied STOP. The `motion.stop_all` action details and
result share a `verification` field. Its call samples only the axes with
both a STOP path and a position inquiry. If none qualify, the source is
`unavailable`.
A lost connection or process crash can prevent delivery.

Use `visca_motion` with `action: "is_moving"` and optional `window_ms`
(default 100) or `action: "wait_until_idle"` with optional `interval_ms`
(default 100) and `timeout_ms`. Each accepts 1 through 60000 ms. Specify
a nonempty array of distinct supported `axes` to narrow observation.
Omitting it selects available movement axes, falling back to available
position inquiries. Sampling can miss motion outside its observation window.

An unknown tool is a JSON-RPC error. A known tool with invalid arguments
returns `isError: true`. Check `error.field`, `error.unit` and
`error.expected` where present. Its `next_call` helps inspect the selected
camera or control. Invalid inputs never open a connection.

For an execution failure, inspect `isError`, `next_action`, `error.kind`,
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

Use `resources/list` or the `visca://cameras/{camera}/{group}` template.
`visca://cameras/lectern/capabilities` returns the compact index.
`visca://cameras/lectern/profile` returns the detailed hardware profile.
In `visca://cameras/lectern/zoom`, look under
`properties.position` for the same reading structure as `visca_read`.

A snapshot reads parameter-free properties and state cache entries. It
never guesses an index or zoom domain and never polls raw extensions.
Entries marked `explicit_only` point back to `visca_read`. A failed refresh can
leave a `stale` value from the same session or an `unknown` entry. A
missing or unsupported property is not evidence of a zero or false value.
Where an inquiry is available, use a fresh reading to verify a write.

Use `resources/subscribe` on a session-based client or
`subscriptions/listen` on a request-scoped client. A resource-updated
notification tells you which URI to read again. Subscribers to a URI
share a poller and a timestamped sample. The poller observes the profile's
inquiry spacing, refreshes on relevant changes and recovers from diagnostic
gaps. A slow reader can skip intermediate states. The last listener leaving
releases the poller. Subscribe to `visca://cameras/lectern/diagnostics` for
bounded session events. After a gap, read current state again.

Both prompts are read-only. Use `visca_preflight` for a property check.
Supply both `group` and `property` or omit both to prefer zoom position,
falling back to an available automatic property. Use `visca_shot_plan`
for a zoom plan, optionally passing a decimal `position` string.
Compare `read_schema` with `write_schema` and check `can_control`,
`requested_position` and `within_range`. An impossible position produces
a report without camera I/O. An available reading includes its own
freshness and any write warning. Completions use camera and group context.
Position suggestions stay inside the writable range.
Enable `--workflow-skill` to offer the optional `visca-workflow` skill and `skill://visca-workflow/SKILL.md`.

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
  The form describes the consequence, camera and selected values. Review
  them before checking `approve` and accepting the form. Approval is
  single-use and bound to the exact call, caller scope and camera session.
  Session-based clients answer the form directly. Request-scoped
  clients continue the same call with the returned request state and input
  response. The form expires in 30 seconds. Missing, declined, expired,
  replayed or changed responses cannot authorize a write.
- A session-based operation reference is scoped to its MCP peer.
  Request-scoped clients without an authenticated host identity use
  short-lived bearer references. Treat operation references and pending
  form state as private. Use the host hooks below for multiple trust domains.

## Embed in a Rust host

Enable `mcp` on `grafton-visca`. Use a compatible `rmcp` 3.x dependency
(starting at 3.16) and a Tokio runtime. The server implements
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

Version 2.2.0 keeps the 2.1 tool names and request shapes.
The shared owner enforces the same 1 through 10000 ms drive range.
The output schema now includes that upper bound. For FR7 Push AF, wait
for release or confirm an explicit release before starting another hold
on the same camera. This also applies to an embedding host.

The optional MCP features are a backward-compatible addition in 2.1.0
under [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
Existing applications can keep
the default blocking build, async signatures and Rust 1.98.
On both Rust facades and MCP, the shared owner tracks Sony Push AF
release independently of manual focus STOP. A halt can send both together,
each with its own urgent slot and result.

The Rust contract includes `grafton_visca::mcp`, its feature flags, and
the `rmcp` and Tokio types in public signatures. An incompatible SDK
upgrade requires a compatibility layer or a major release.

The client contract includes tool and prompt names, argument and result
semantics, units, resource URIs, CLI flags and defaults. Once released,
removing or renaming a supported entry, requiring an optional argument
or changing units requires a compatible transition or a breaking release.
Clients should accept additional result fields and use discovery to find
available operations and ranges per camera. Availability depends on
profile, access and configuration.
