# grafton-visca for Python

Inspect camera profiles offline and use a native VISCA session over TCP, UDP
or serial on standard CPython 3.11 through 3.15.

## Installation and discovery

The wheel includes the native extension and type information. You need
standard CPython 3.11 through 3.15 with the GIL enabled. The extension
uses the `cp311-abi3` stable ABI. Rust and an MCP service are unnecessary.

| System | CPU | Minimum platform | Release wheel tag |
| --- | --- | --- | --- |
| Linux | x86-64 | glibc 2.17 | `manylinux_2_17_x86_64` (also `manylinux2014_x86_64`) |
| Windows | x86-64 | Windows 10 | `win_amd64` |
| macOS | Apple silicon | macOS 11 | `macosx_11_0_arm64` |

Use an interpreter built for the listed CPU and supported on your OS.
The interpreter may require a newer system. There are no release wheels
for musl (including Alpine), native Linux arm64, Intel macOS, Windows
arm64, free-threaded CPython or PyPy. Development builds can require a
newer Linux runtime.

After publication, install from the package index with
`python -m pip install --only-binary=:all: grafton-visca`. For a local
artifact, replace the package name with the wheel path. If pip cannot
find a matching distribution, check the published versions and compare
`python -m pip debug --verbose` with the tags above. Check the interpreter
and CPU in that environment, especially under emulation.

The Python version is independent of the Rust release. `RUST_BUILD`
records the linked crate version, Git revision and compiler.

```python
from grafton_visca import Camera, Profile

profile = Profile.get("ptzoptics_g2")
with Camera.tcp("192.0.2.10", profile=profile) as camera:
    print(camera.power.status().name)
    print(camera.pan_tilt.position())
    print(camera.zoom.position())
    print(camera.focus.position())
```

[Run the example](https://github.com/GrantSparks/grafton-visca/blob/python-v0.1.0/python/examples/inquiries.py) with a host or `host:port`.
Each inquiry reads the camera again. Lens positions are exact register
codes. Pan and tilt are degrees, positive right and up. Power can also
report a circuit error. These calls never return a cached setting.

`Profile.all()` is offline. `Profile.get()` requires an exact identifier.
Inspect `profile.transports` for default ports and serial compatibility,
`profile.typed_controls` for Rust capabilities, and `profile.facts` for the
full immutable Rust specification including encodings and any gaps in code
ranges. Only the controls described here have Python methods. Missing
domains and unavailable limits are `None`. Focus orientation can be
`FocusNearEnd.UNKNOWN`. No angle conversion is inferred for a profile with
unknown geometry.

Use `Camera.udp(address, profile=fr7, mount=Mount.CEILING)` for a ceiling-mounted
Sony FR7. The profile selects sequence-numbered Sony framing. Match the
camera's existing installation. Inspect `fr7.pan_tilt.tilt_for(Mount.CEILING)`
before moving it. Fixed-range cameras reject an explicit mount.

## Ownership and serial addressing

An IP session has one logical camera. The VISCA IP address byte is always
`0x81`. Register individual IDs 1–7 for serial. `Camera.serial(port, profile=p,
camera_id=2, baud_rate=9600)` opens a single camera. Open an existing bus
once to address multiple cameras without resetting or assigning addresses.

```python
from grafton_visca import Profile, SerialBus, Target

g2 = Profile.get("ptzoptics_g2")
with SerialBus.open("/dev/ttyUSB0", targets=[Target(1, g2), Target(2, g2)]) as bus:
    print(bus.camera(2).zoom.position())
```

The camera's `target`, `power`, `pan_tilt`, `zoom`, `focus`, `presets` and
`motion` properties are read-only. Each camera keeps the same control views
and the canonical registry profile for its lifetime. If earlier code assigned
another target or copied a control between cameras, select the other endpoint
with `bus.camera(id)` instead. This also applies to `AsyncSerialBus`.

Views retain the owner. Closing any camera on a bus closes the entire
connection. `close()` is idempotent, wakes pending work and waits for transport
teardown. Using a closed view raises `SessionClosed`. If the context body and
teardown both fail, the body exception propagates with a note. The secondary
failure is available as `close_error`. Closing a connection alone gives no
evidence of physical rest.

Catch `ViscaError` and inspect `kind`, `stage`, `certainty`, `recovery` and
`retry_after_seconds`. Where the protocol gives no stage or certainty the
corresponding value is `None`. Only `Recovery.RESUBMIT` permits repeating
a command. Reconcile an uncertain result by checking current state.

Keep cameras, control views and receipts in the process that opened them.
A worker can raise a `ViscaError` or `DriveError` through a process pool.
The supervisor receives the structured failure or complete drive report,
including any exception notes. For example, when the worker has closed its
session, a supervisor can arrange a fresh inquiry before deciding what to do.

```python
from grafton_visca import DriveError, Recovery, ViscaError

try:
    result = future.result()
except ViscaError as error:
    if error.recovery is Recovery.RECONCILE:
        request_state_check(error.operation_id, error.axes)
    raise
except DriveError as error:
    request_state_check(error.report.id, error.report.axes)
    raise
```

Here `request_state_check` is application code. It must not replay the move.

## Movement and recovery

Keep the entire movement area clear. Use `pan_tilt.home()`,
`pan_tilt.reset()`, `pan_tilt.absolute(pan_degrees, tilt_degrees, pan_speed=…,
tilt_speed=…)`, `pan_tilt.relative(...)`, `zoom.set_position(zoom_code)`,
`focus.set_position(focus_code)`, `focus.infinity()` or
`presets.recall(number)` where supported. Speeds are exact protocol codes
and presets are zero-based. Zero is a valid preset and can be a valid
lens code. Choose the target deliberately.

Both facades accept built-in `int` for lens codes, speeds and preset numbers,
and built-in `int` or `float` for degrees and drive durations in seconds.
Convert other numeric types explicitly. Booleans and numeric subclasses
raise a `TypeError` naming the parameter. Boolean options such as
`high_resolution` still take `True` or `False`. Integers outside signed
64-bit storage for a code or too large to convert to a float for degrees
or duration raise `OverflowError`.

Rust checks finite angles at Python precision against the selected profile
and mount before rounding. Absolute positions use the inclusive limits in
`profile.pan_tilt.pan_degrees` and `profile.pan_tilt.tilt_for(mount).degrees`
where available. Relative moves use the signed span of each raw axis before
endpoint rounding. An offset within that span does not guarantee room to
move from the current position. Unsupported or out-of-range requests raise
`ViscaError`. These validation failures send no command.

[The movement example](https://github.com/GrantSparks/grafton-visca/blob/python-v0.1.0/python/examples/movement.py) waits twice on one receipt.

```python
from grafton_visca import ObservationTimeout

move = camera.pan_tilt.home()
move.applied(timeout=2.0)
try:
    evidence = move.settled(timeout=1.0)
except ObservationTimeout:
    evidence = move.settled(timeout=5.0)
```

| Evidence | What to do |
| --- | --- |
| A returned operation | Save its session-local `id` and retain the handle. Admission can precede the write and ACK. |
| ACK | A command socket has accepted the request. Keep waiting for application. |
| `applied()` succeeds | The command completed at the protocol level. Wait for settlement on a targeted move if needed. |
| `ProfileCompletion` | The selected profile treats completion as settlement for these axes. |
| `ObservedStable` | Compare `window_seconds` and the raw-code `tolerance` with the application's requirements. A stationary camera can still be away from its target. |
| `ObservationTimeout` | Wait again on **the same receipt**. The timeout in seconds bounds observation only. A second settlement attempt can request new samples. |
| `Superseded` | Later motion or a halt prevents attribution. Check the affected axes and current position before acting. |
| `SettlementObservationFailed` | The move applied. Examine `failure.cause` and make a fresh inquiry without replaying the move. |
| `ConcurrentWaitError` | One waiter owns this receipt. Finish that wait or issue a separate urgent STOP. Other operations and cameras remain available. |
| `cancel()` returns `CANCELLED` or `COMPLETED` | Cancellation or completion won. A second call observes that same intent. Neither outcome establishes physical rest. |
| `CancellationNotSupported` or a failed cancellation | Keep the receipt to observe the original command. Reconcile any uncertain result independently. |

Dropping the receipt detaches observation. Use `pan_tilt.stop()`,
`zoom.stop()`, `zoom.stop(high_resolution=True)` or `focus.stop()` to get
an applied-only receipt. For an emergency halt call
`camera.motion.stop_all()`. Its urgent path fences older queued movement.
Inspect `pan_tilt`, `zoom` and `focus` in the resulting `HaltReport` even
after one success. On an FR7 the same halt can send both a manual lens STOP
and a Push AF release. Inspect `focus_stop` and `push_auto_focus_release`
separately. Each has its own `status` and `failure`. If either fails,
`focus.status` is `HaltStatus.FAILED`. An action can also be
`NOT_REQUESTED` or `UNSUPPORTED`. Verify rest independently.

## Asyncio and cancellation

Use the application's running loop. The paired [camera example](https://github.com/GrantSparks/grafton-visca/blob/python-v0.1.0/python/examples/multi_camera.py)
opens two connections and reads them concurrently.

```python
import asyncio
from grafton_visca import AsyncCamera, Profile


async def zoom_positions(left: str, right: str):
    profile = Profile.get("ptzoptics_g2")
    async with (
        AsyncCamera.tcp(left, profile=profile) as a,
        AsyncCamera.tcp(right, profile=profile) as b,
    ):
        return await asyncio.gather(a.zoom.position(), b.zoom.position())
```

`AsyncCamera.udp`, `AsyncCamera.serial` and `AsyncSerialBus.open` take
the same options as their blocking equivalents. Use a connection plan once,
either with `async with` or with `camera = await AsyncCamera.tcp(...)` and
`await camera.aclose()` in a `finally` block. Sessions and their views and
receipts belong to the loop that opened them. Cross-loop calls raise
`LoopMismatch`. A later `asyncio.run` can open fresh connections. Each
connection has its own owner on one shared, bounded Tokio runtime.

Await each submission, then keep its receipt. Cancelling a task before it
starts makes no request. Once submission starts, the owner can admit the
move even if the caller never receives a receipt. To retain a handle across
cancellation, keep a strong reference to the submission task and shield
that **ordinary targeted submission**.

```python
submission = asyncio.create_task(camera.pan_tilt.home())
try:
    move = await asyncio.shield(submission)
except asyncio.CancelledError:
    move = await submission
    # Hand the receipt to the application's recovery path before propagating.
    pending_moves[move.id] = move
    raise
```

If admission is uncertain and no receipt survived, use a fresh inquiry or
an urgent `await camera.motion.stop_all()` and check each outcome. Never
repeat a move to get its receipt. Cancelling `await move.applied()` or
`await move.settled()` raises `asyncio.CancelledError` and releases the
waiter. The same receipt can wait again or request protocol cancellation
with `await move.cancel()`. A second simultaneous waiter fails immediately.
An issued protocol cancellation can still take effect after its observer
is cancelled. Other inquiries and urgent stops can proceed independently.

## Bounded continuous movement

The [blocking and asyncio examples](https://github.com/GrantSparks/grafton-visca/blob/python-v0.1.0/python/examples/drive.py) use a 250 ms zoom.

```python
from grafton_visca import ZoomDirection

report = await camera.zoom.drive_for(ZoomDirection.IN, duration=0.25, speed=3)
report.raise_for_failure()
```

For a blocking camera omit `await`. The only continuous controls exposed
by the Python API are bounded. Keep the full motion area clear before use.

| Control | Arguments |
| --- | --- |
| `pan_tilt.drive_for` | A `PanTiltDirection`, `pan_speed` and `tilt_speed` codes |
| `zoom.drive_for` | `ZoomDirection.IN` or `.OUT`, optional `speed` code. High-resolution zoom requires `high_resolution=True` and a code from `profile.zoom.high_resolution_speed`. Zero selects the slowest speed. |
| `focus.drive_for` | `FocusDirection.NEAR` or `.FAR` with optional `speed` code |
| `focus.push_auto_focus_for` | Hold the button for the requested time and send the matching release where supported. |

Every call requires a keyword `duration` in **seconds**, from 0.001 to 10
inclusive. The binding checks the original finite value and rounds to the
nearest millisecond, with half milliseconds rounded up. The profile must
support the movement and its exact STOP or release. The Rust owner counts
queueing against the duration and schedules STOP on its monotonic clock.
Pacing and transport delays can extend the time to physical application.

`DriveReport` includes the session-local `id`, camera `target`, `axes`,
`duration_seconds` after rounding, `cleanup`, `application`, any drive `failure`,
`stop_reason`, `replacement_unconfirmed` and the separate `halt` report.
`cleanup` identifies the planned `DriveCleanup` even when no command was
sent. It distinguishes `ZOOM_STOP` from `ZOOM_HIGH_RESOLUTION_STOP` and
`FOCUS_STOP` from `PUSH_AUTO_FOCUS_RELEASE` in drained reports.
Check `stop_applied` and `halt` for evidence. A drive can be unconfirmed
while its STOP applied, or the camera can confirm the drive and fail to
answer STOP.
`raise_for_failure()` requires confirmed drive and STOP application with
no uncertain replacement. Catch `DriveError` to inspect its `report`.

- An expired, abandoned or shutting-down drive gets its matching STOP
  when it could have affected the camera. Uncertain drive failure can
  trigger cleanup early. A never-started drive has no STOP.
- A confirmed replacement can supersede the drive. In that case `halt`
  is absent and the replacement may still be moving. An ACK alone keeps
  the previous STOP due. If `replacement_unconfirmed` is true, a later
  movement may have taken effect. Check the camera independently.
- An FR7 Push AF hold is independent of lens movement. A preset recall,
  focus move or manual STOP leaves the button release due. A manual
  drive retains its own STOP. Only a confirmed release, including one
  sent by `motion.stop_all()`, can supersede the hold. A second press on
  this target fails admission until release is confirmed. See
  [recovering Push AF](#recovering-push-af) before retrying.
- Await an async drive directly. Cancellation requests withdrawal before
  admission or expedited STOP afterwards and preserves `asyncio.CancelledError`.
  A blocking drive checks for Python signals during the wait. On the main
  thread Ctrl-C raises `KeyboardInterrupt` and requests the same cleanup.
  A blocked interpreter or a signal handler that delays or suppresses the
  exception can delay interruption. The owner keeps the original deadline.
- A custom SIGINT handler can raise `KeyboardInterrupt` to unwind the
  blocking drive. Let the surrounding `with` block close the camera, or
  call `close()` in an outer `finally`. Calling `close()` on the same
  session from the interrupted drive raises `RuntimeError` before starting
  shutdown. A different thread can still close the connection and wait
  for the observer to finish handing off the report.
- Each drive reserves cleanup capacity before moving and a result slot
  until successful handoff. Interruption, cancellation or failed conversion
  leaves each completed report in the session, even if STOP had finished.
  Drain regularly with `camera.take_drive_reports()` to free these slots for
  **all** addresses. The limit is the session's ordinary capacity plus its
  urgent reserves (four for an FR7). At the limit, new bounded drives
  raise `QueueFull` before movement. Urgent STOP and close remain available.
- A live async session accepts drains only on its owning loop, including
  while closing. After `close()` or `await camera.aclose()` finishes,
  drain from any thread to include outstanding cleanup. A report can be
  drained only once.
- Context exit waits for outstanding STOPs. An undrained failed STOP
  raises `DriveError` on close. Multiple failures form an exception group.
  If the context body already failed, its exception stays primary with
  a note, and `camera.close_error` and the reports remain readable.

Use `motion.stop_all()` for urgent intervention and inspect every axis.
When a special release is required, inspect that exact outcome as well.
A confirmed STOP is protocol evidence only. A dead process, runtime
stall, lost connection or loss of power can prevent delivery. On raw
TCP and serial, correlation assumes a first answer to every request in
wire order. Missing or reordered first answers can defeat attribution.
Check the camera independently if any outcome is uncertain.

### Recovering Push AF

If the FR7 rejected button-up or its reply was lost, check the camera
and the report before intervening. Keep the original session open.
`focus.stop()` only stops manual focus. To send button-up alone, even
after a later manual drive, use the applied-only operation below.

```python
# Blocking
release = camera.focus.push_auto_focus_release()
release.applied()
```

```python
# Asyncio
release = await camera.focus.push_auto_focus_release()
await release.applied()
```

An observation timeout leaves the receipt available for another wait.
A rejection or missing confirmation keeps the next hold blocked. Once
release is confirmed, `focus.push_auto_focus_for(duration=...)` is
available again. It is the only way to press the button in Python.
After teardown, `take_drive_reports()` can still identify the failure,
but you can no longer submit recovery commands on that connection.

### Timing and hardware

The tests use scripted peers and the Rust camera simulator. Register
readback demonstrates protocol state only. The simulator cannot establish
real lens travel, physical timing or safety. On loopback the short test
requires the matching STOP between 100 and 550 ms after the first write
for a 250 ms drive, while Python is busy or stalled for 700 ms. A separate
Rust process timestamps both frames. The bound applies only to this fixture.
Hardware timing depends on the device and transport.
