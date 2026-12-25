# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

The Rust 2.2.0 candidate adds bounded drives to the existing 2.1 API.
The Python 0.1.0 package has an independent release cycle. See the
[2.1 upgrade notes](docs/usage_2_0.md#upgrading-from-210) (#1177).

### Added

- The isolated `grafton-visca` Python wheel exposes the Rust registry,
  blocking TCP, UDP and shared serial sessions, fresh power and position
  inquiries, and structured failure and recovery information. Read-only
  targets and control views stay bound to the registered camera (#1165, #1174).
- Python operations retain a stable ID across waits, timeouts and cancellation.
  Targeted operations expose settlement evidence. Axis STOPs and the urgent
  all-axis halt preserve individual protocol outcomes (#1166).
- Structured Python failures and drive reports retain their evidence and
  notes across copying and worker process boundaries (#1173).
- Python `AsyncCamera` and `AsyncSerialBus` run on the application’s asyncio
  loop. Cancelling an ordinary observation leaves its native receipt available
  for another wait or a protocol cancellation request (#1167).
- Bounded Python pan/tilt, zoom and focus drives use the Rust owner's
  monotonic deadline and matching STOP. Blocking interruptions and async
  cancellation preserve abandoned reports and cleanup failures through
  session close. `DriveReport.cleanup` identifies the planned action.
  Each retained report occupies a bounded session slot until drained
  (#1168, #1170, #1171, #1181).
- Both Python facades expose `focus.push_auto_focus_release()` for
  same-session button-up recovery. Wait for application to confirm
  release before starting another bounded hold (#1180).
- Blocking Python `close()` raises `RuntimeError` when called from its
  own active drive. A signal handler can unwind the drive and leave
  teardown to the surrounding context (#1182).
- Blocking and async cameras now accept typed, bounded movements through
  `Camera::drive_for`. The session owner schedules the matching STOP or
  release, including on caller loss and orderly shutdown. Inspect separate
  movement and STOP evidence in `operation::DriveReport`. The `cleanup`
  field identifies the planned STOP or release even in abandoned reports
  collected with `Session::take_drive_reports`. A protected permit keeps
  cleanup available when caller queues fill. MCP uses the same owner and
  duration limits. Ordinary operations detach on drop (#1164, #1178, #1181).
- Rust adapters can use `Camera::start_drive_for`, `PendingDrive::wait`
  and `Session::claim_drive_reports` to keep results reserved during
  interruptible waits and fallible delivery (#1170, #1171).
- FR7 Push AF holds retain their own release through focus movement and
  preset recall. The owner rejects another press on the same camera until
  release is confirmed (#1169).
- Python motion commands require explicit numeric inputs and check angles
  before narrowing. Rust exposes the selected mount's absolute and relative
  degree bounds through `TargetRegistration` (#1172).

### Changed

- An urgent halt covers manual focus and a held Push AF button together.
  Rust, Python and MCP retain the combined focus result and expose each action's
  outcome. Each independent path has a control slot, up to four per target.
  The two zoom encodings still share one slot (#1178, #1179).
- CI and publication now use `actions/checkout` v7.0.1, and CI uploads artifacts
  with `actions/upload-artifact` v7.0.2. Both actions declare Node.js 24.
- Existing Linux, Windows and macOS jobs check binary wheel installs on
  standard CPython 3.11 and 3.15 when relevant inputs change. Known
  Linux-only fixtures skip the other two wheel builds. Windows runs
  the timing-sensitive STOP checks before overlapping wheel validation
  with the remaining integration tests (#1165, #1175).
- Python release checks cover glibc 2.17 on Linux x86-64, Windows x86-64
  and macOS 11 arm64 wheels. The release workflow verifies the complete
  artifact set and rendered package description before publication (#1176).

## [2.1.0] - 2026-12-22

MCP is opt-in. The default blocking build and Rust 1.98 minimum are unchanged.

**Upgrading PTZOptics G2 installations.** Check saved shots before use.
The corrected tilt range is approximately −27.87° to +83.61°, so a 90°
target now fails validation. Camera presets and raw VISCA positions are
unchanged. See the [migration steps](docs/camera_profile_support.md#ptzoptics-g2-pan-and-tilt-calibration).

### Added

- The optional `mcp` feature adds the read-only-by-default `grafton-visca-mcp`
  stdio server and `mcp::ViscaServer` for embedding in `rmcp` 3.x hosts
  (3.16 or later). Share named cameras, check an action's limits,
  plan a shot and opt into typed control
  with optional confirmation. Pan and tilt bounds follow the registered
  profile and mount. Results include verification guidance and
  follow-up calls to resume observation without repeating a move. Add
  `mcp-http` for loopback Streamable HTTP or `test-utils` to
  [rehearse without hardware](docs/mcp.md) (#1158).
- The session owner schedules a matching STOP for each bounded MCP drive.
  A rejected replacement keeps the original deadline. A confirmed later
  move on the same camera and axis retires it, including moves submitted
  by the embedding host (#1158).
- `ViscaCameraSimulator` now answers the remaining G2 inquiries used in
  rehearsal, including anti-flicker, menu visibility, flip, gamma,
  sharpness, white-balance sensitivity and channel gain and tuning (#1158).

### Changed

- On `PtzOpticsG2`, `PtzOpticsG3` and `PtzOptics30x`, red and blue tuning
  now read and write independent trims for Auto, One Push and VAR white
  balance. Earlier tuning calls read or overwrote the stored manual gains,
  even when setting a neutral trim. This corrects the shared-register claim
  published for #688 in #707. Check your saved gains before switching to
  Manual. If you relied on the old effect, use `set_red_gain` and
  `set_blue_gain` (#1161).
- `set_ndi_quality` now sends the documented five-byte PTZOptics command,
  correcting the six-byte form recorded in #688. **Save custom encoder
  settings first.** A call that previously failed can now apply a camera
  preset that replaces resolution, bitrate, frame rate and keyframe interval.
  Returning to the previous quality does not restore custom values (#1161).

### Fixed

- `PtzOpticsG2` and legacy G2 `PtzOptics30x` use 14.2 pan and 15.5 tilt
  units per degree for moves, limits and readback. Raw limits stay the
  same. Regenerate saved built-in profiles and [convert stored angles](docs/camera_profile_support.md#ptzoptics-g2-pan-and-tilt-calibration)
  to reproduce earlier poses (#1160).
- The shared owner treats Sony Push AF release as a focus STOP. A halt now
  releases a held Push AF button when that was the last continuous focus
  command that may have taken effect. Release uses the same reserved
  admission and standard retry policy as other STOPs (#1158).

## [2.0.0] - 2026-11-19

2.0 is a breaking upgrade from 1.x, with owner-backed sessions, matching
blocking and async camera APIs, checked values and source-backed profiles.
See [the migration guide](docs/migration_2_0.md) for caller changes.

Rust 1.98 is the minimum supported version. Blocking is enabled by default.
For an async-only build, disable default features and select `runtime-tokio`
or `runtime-smol`. See [feature selection](docs/usage_2_0.md#feature-selection)
for custom executors and optional integrations.

Raw serial and Sony UDP remain accepted known limitations. Source-backed
packet fixtures and software tests do not establish physical-camera
verification.

### Added

- `CameraConfig::with_mount` carries the selected installation into single-camera
  sessions and persisted configurations. FR7 Ceiling positions use −210°…+15°
  before I/O; fixed-range profiles refuse a mount override at validation (#1022).
- Wide dynamic range and motion-sync enable setters retain their last applied
  values through `state_cache().exposure().wide_dynamic_range()` and
  `state_cache().motion_sync().enabled()`. Both keys stay unknown until applied,
  and uncertain writes invalidate them (#1028).

- `wire::Nibbles` provides total fixed-width `value`, `signed` and `halves`
  accessors for exact nibble layouts. Zero-extension helpers require enough
  digits at compile time and continue to reject nonzero padding; indexed
  accessors retain their checked `Option` results (#994).

- Release gates verify characterization-test citations and generate the request
  semantics tables from the command ledger. The owner safe-retry allocation
  baseline is restored for raw and Sony framing (#959). The request semantics
  guide traces iris, ND filter, preset recall and write-only state through
  their current preparation and owner paths (#1142).

- (#933) Community profile promotion tools: per-surface encoding families,
  `profile_spec export` and `check`, JSON-aligned registry facts, and an ignored
  read-only inquiry probe with a scripted report-schema test. Runtime hardware
  suites select a registered profile through `ProfileId` and `AnyProfile`.

- Sony FR7 exposes 17 sourced control families through static and dynamic
  nouns and canonical typed inquiries: AE-level adjustments, automatic
  gain/shutter/iris, counted iris movement, preset white and Memory A white
  balance, ATW offsets, black/detail/knee settings, high-resolution zoom,
  Clear Image Zoom readback, and preset speed/duration settings. Values use
  the R7 domains, including fractional gains and narrower Memory A Kelvin
  steps; readback checks exact lengths, padding and value codes. Iris steps
  return applied-only operations, and high-resolution zoom participates in
  motion halt fences. Clear Image Zoom adds no direct-positioning command.
  Parameterized queries own checked arguments; preset queries and settings
  enforce the selected target's highest preset before encoding. Separate
  preset speeds use raw bytes, common speeds two nibbles, and durations three
  nibbles in tenths of a second (#894).

- `DiagnosticIgnoreReason::ReplyShapeMismatch` and
  `MetricsSnapshot::ignored_reply_shape_mismatches` expose discarded raw inquiry
  payloads whose shape no retained inquiry admits (#892).

- Raw inquiry admission reserves at most 16 exact payload-shape declarations
  per target across admitted requests, unpaid replies and holds. A new class
  beyond that limit returns `InquiryShapeCapacityExhausted` before admission:
  `PreAdmission` / `NotAccepted` with `Recovery::Abandon`. Existing classes
  and the session remain available (#892).

- Serial startup has a bounded fuzz target for arbitrary bus input, I/O results
  and timing ticks, with reply/noise/echo seeds also exercised on stable (#887).

- `PayloadShape` describes an inquiry's decoded data width and nibble
  structure. `Inquiry::payload_shape` defaults to `Unknown`. Custom raw
  inquiries can declare their decoder's shape with `with_payload_shape`.
  Exact `Bytes` and `Nibbles` counts take `NonZeroUsize`. A raw declaration
  wider than the configured reply frame minus its three framing bytes returns
  `InvalidParameter` before admission or I/O. Built-in and canonical derived
  inquiries get their shape from the decoder table, and pan/tilt position
  shapes use the same per-profile axis words as decoding. On raw VISCA, the
  first `FF` ends the frame before the shape check (#892, #1116, #1137).

- `test-utils` (#832, #884): `testkit::ManualClock`, a virtual clock for owner
  deadline tests. A blocking session opened with `ManualClock::open_blocking_session` or
  `open_blocking_camera_session`, and an async session run on the new
  `testkit::ManualClockExecutor`, measure every deadline on virtual time, which
  moves on `advance` or, as Tokio's paused clock does, once every participant
  (`ManualClock::enter`, `ManualClock::spawn`, or a task on the executor) is
  blocked on the clock. The thread-bound `ClockParticipant` guard is required
  when opening a blocking session and must belong to the same clock. Spawned
  participants return a `ClockJoinHandle` whose joins also wait on virtual time.
  Wait cleanup is unwind-safe; explicit advances preserve automatic progress,
  overflowing advances end pending finite waits, and diagnostic subscription
  timeouts use the session's clock. `ManualClockExecutor::local` drives async
  tests without a runtime; `run_until` returns when its future completes without
  draining periodic background tasks.

### Changed

- The README starts with a read-only quickstart and an example that runs
  without a camera. Detailed control availability is in the
  [camera profile guide](docs/camera_profile_support.md#built-in-controls).

- Applied-only operation handles retain just the state needed to observe
  application and cancellation. Continuous drives and STOPs still supersede
  earlier position polling on the same target and axes (#1111).

- **BREAKING**: `Error::UnsupportedTransport` describes mismatches for both
  built-in and custom profiles. It carries the model name, an optional
  `ProfileId`, and a `StandardTransport`. Use `CameraConfig::validate()` in
  place of `TransportOptions::validate_for_profile` (#1086).

- **BREAKING**: `ProfileSpec` drops unenforced pan/tilt, preset, power and
  image facts. `PowerCaps::standby` is a boolean, and
  `Capabilities::inquiries` replaces `InquirySupport`. Regenerate saved
  profile specs (#1093).

- **BREAKING**: `Runtime` has one checked connection hook per transport kind.
  TCP and UDP take a parsed `NetworkEndpoint`, `TcpConnect` or `UdpConnect`,
  and `IoBounds`. Serial takes `SerialConfig` and `IoBounds`. String hooks
  and direct async transport constructors are removed. `TransportConfig`
  and its presets are removed. Set the network address on the selected TCP or
  UDP options in place of `CameraConfig::with_address`. Caller-owned transports
  report bounds through `HasTransportConfig::io_bounds()` (#1089, #1090).

- **BREAKING**: `subscribe_diagnostics` takes a checked `DiagnosticCapacity` and
  `OperationalTuning::with_retry_limit` takes a checked `RetryLimit`. Values
  outside the declared bounds are refused at construction and deserialization.
  Diagnostic facade handles replace the forwarding subscription wrapper (#1098).

- **BREAKING**: `runtime::Executor` requires only `Timer`/`timer`,
  `spawn_detached`, `sleep` and `now`. This removes `Join`, `Detach`,
  `spawn_with_detach`, `spawn`, `spawn_bg`, `block_on`, `ExecError` and the
  testkit's `TaskJoin` (#1091).

- **BREAKING**: PTZOptics profiles accept the full byte for the documented
  iris, shutter, gain and bright registers. `ExposureCaps::shutter_codes`
  defines raw positioning independently of the `shutter_speeds` time table,
  which PTZOptics profiles leave empty (#1092).

- **BREAKING**: `DiagnosticEvent::SessionEnded { status, reason }` replaces
  `SessionChanged` and carries a terminal `observability::SessionEndStatus`.
  `DiagnosticPhase::Displaced` reports a Sony command whose socket the camera
  reassigned (#1075).

- **BREAKING**: `MotionQuery` and `MovementTolerance` use private fields with
  getters and `with_*` setters. Tolerance magnitudes are unsigned, and
  deserialization rejects a zero `MotionQuery` window (#1076).

- **BREAKING**: `WhiteBalanceCaps::color_temperature_range()` derives its
  endpoints from the accepted Kelvin steps. Saved profile specs omit the
  former `color_temp_range` key (#1087).

- **BREAKING**: Removed `profiles::ProfileGroup`, the `ProfileId` fact
  accessors already available through `ProfileId::spec()`, `ProfileId`'s
  `Default` implementation and the unused `types::FStop` (#1094).

- A movement or preset command with a zero retry limit reports its own
  timeout or rejection, as a `Never` request does. A halt fence or cancellation
  intent can no longer replace that result during a retry decision with zero
  retries available (#1079).

- Target-bound noun constructors capture intent. Preparation validates and
  encodes drives, degree positions, pan/tilt STOP and limits, and preset
  recall speed using the receiving camera's profile and mount.
  `TargetRegistration::encode` uses the same path for byte inspection
  (#893, #1039, #1072).
- **BREAKING**: Raw request constructors refuse the broadcast address `0x88`
  and frames without a message body. Preparation also refuses downstream
  requests that encode a frame without a message body (#1085).

- **BREAKING**: `SubmissionClass` is the public request priority type.
  Removed `request::ControlClass`, its conversion from `SubmissionClass`
  and the `control_class()` accessors on submission classes, policies and
  raw requests. Read the ordinary class with `submission_class()`.
  Typed STOPs and owner-issued cancellation use the urgent lane (#1077).

- **BREAKING**: Targeted noun methods require settlement for every affected
  axis. `GenericVisca` no longer offers `pan_tilt().home()`,
  `pan_tilt().reset()` or `presets().recall()` (#1038, #1071).

- **BREAKING**: `ViscaCameraSimulator::new` takes a checked `SimulatorConfig`.
  `SimulatorBuilder` is removed. Use `ViscaCameraSimulator::default()` for the
  default configuration (#1099).

- Builds link only the dependencies their features use; `async-lock` is no
  longer a direct dependency (#1102).

- **BREAKING**: `Error::MotionSuperseded.axes` reports the request's declared
  axes that a halt fence covers, whether the engine suppresses a queued
  request, refuses admission, or suppresses a retry (#1073).

- Published library packages include their self-contained unit tests and fixture
  data. Repository integration suites and compile contracts stay in the source
  checkout (#1064).
- **BREAKING**: `PanTiltLimitUpdate::set` and `position` use `PanTiltPosition`
  in applied degrees. The serialized `position` key is required and holds
  either the position in degrees or `null` for a cleared limit (#1049, #1088).

- **BREAKING**: Per-target `Error` variants and constructors and
  `DiagnosticEvent` target fields use `IndividualCameraId`. Their debug and
  display text use the individual identity, and schemas bound targets to
  camera IDs 1 through 7 (#1056).

- **BREAKING**: Diagnostic events use the same `OperationId` as handles and
  errors. `DiagnosticId` and the numeric `OperationId::get` and
  `OperationId::as_nonzero` accessors are removed (#1055).

- **BREAKING**: `DiagnosticEvent::AppliedState` and `cache_updates` report
  exact cache commits. Invalidations emit `DiagnosticEvent::StateInvalidated`
  and increment `cache_invalidations`, which every serialized metrics snapshot
  must include (#1043, #1088).

- **BREAKING**: The `ImageFlipMode` state-cache key and `ImageState::flip_mode`
  are removed. Read the combined orientation with `image().flip_mode()` (#1053).
- **BREAKING**: Removed the `Stop` variant of `types::PanTiltDirection`.
  End a continuous drive with `pan_tilt().stop()` (#1058).
- **BREAKING**: `PanTiltCaps::geometry` now contains optional
  `PanTiltGeometry` facts for degree positioning. Generic VISCA withholds
  degree positioning, limits, pan/tilt readback and settlement. Generic VISCA
  focus positions are limited to the shared `0x1000..=0xC000` interval.
  Regenerate saved profile specs for the new geometry field (#1038).

- **BREAKING**: Downstream `CompileTimeProfile` implementations declare
  `DOMAINS` and `TRANSPORTS` to match their specifications. Typed noun access
  and transport construction require the corresponding declaration (#1051).

- IPv4-mapped endpoints use the configured IPv4 TTL from the first packet (#1044).
- **BREAKING**: Scripted testkit transports require a
  `ScriptedTransportIdentity` at construction. Scripted streams preserve
  unread bytes across reads, datagrams report truncation, and
  `Step::every_send` constructs a persistent responder (#1042).

- **BREAKING**: `zoom::{SetNormalized, NormalizedInquiry}`, `presets::Recall`,
  and `white_balance::SetColorTemperature` use infallible `new` constructors.
  Preparation validates the receiving profile and binds normalized zoom
  requests and replies to its chosen optical or combined range. Normalized zoom
  encoding and decoding require the target profile. A recall reports all
  possible axes until preparation selects its exact axes (#1039).
- **BREAKING**: Removed `Error::InquiryNotCancellable`. Cancellation is
  available through command operation handles (#1052).
- **BREAKING**: Outgoing `transport::FrameMeta::Sony` exposes its complete
  sequence as `u32`; `transport::FrameSequence` is removed from the public API.
  Sony reply identity is decoded once and carried directly to the engine's
  matching correlation index. Owner probes and engine fixtures now exercise
  the same lower-16 path as production for small sequences (#1031).
- **BREAKING**: Async TCP transports no longer expose `split` or separate reader
  and writer halves. Sessions and caller-owned transports use the whole TCP
  transport, with consistent ownership across Tokio and smol (#1034).
- **BREAKING**: `Executor` provides spawning, sleeping, reusable timers and a
  clock; its overridable `timeout` method is removed. Async Sony RESET and
  serial startup use the shared operation-first deadline race (#1024).
- **BREAKING**: `#[value_enum]` payload variants require a `#[value]` checked
  scalar whose wire domain excludes every active unit variant's code. Primitive
  payloads and overlapping domains now fail at compile time, including
  conditional variants and biased wire mappings (#1027).
- **BREAKING**: Picture-effect setters accept only values in the selected profile's
  `ImageCaps::picture_effects` inventory. PTZOptics G2, G3 and 30X admit Off and
  BlackAndWhite; custom profiles can list documented checked extension codes.
  `UnknownPictureEffect` rejects the `FF` frame terminator. The inventory replaces
  `ImageCaps::picture_effect`, removes its `Copy` implementation, and changes the
  persisted `ProfileSpec` image key; regenerate saved specs (#1023).
- **BREAKING**: `CapabilityRange::new` and `CapabilityDomain::new` return checked
  results instead of panicking. Domains take a third `gaps` argument accepting
  a static slice or owned vector; pass an empty vector for a contiguous domain.
  The former `CapabilityDomain::with_gaps` constructor is removed. Invalid
  hand-built digital zoom limits now return no digital range (#1029).
- **BREAKING**: `Request::policy()` returns the policy selected by its sealed
  class: `request::CommandPolicy`, `OperationPolicy`, or `InquiryPolicy`.
  Custom requests replace flat policy constants and accessors with this method;
  raw policies share the same canonical `request` home. Commands and operations
  use `CommandRetryClass`, which excludes inquiry retry semantics, while
  inquiries use `InquiryRetryClass`. The former class-agnostic policy enums
  leave the public API; persisted command and operation policies reject the
  former `"inquiry"` retry alias. STOP policies select `CommandRetryClass::Standard`,
  matching their existing refusal and retry behavior (#1016, #1026, #909, #970).
- **BREAKING**: `Session`'s `Debug` output lists its registered target IDs in
  camera-number order, as in `Session { targets: [IndividualCameraId(1)], .. }`,
  instead of their count (#1033).
- **BREAKING**: `#[value]` refuses derives it does not generate on checked
  scalars. Implement custom defaults using a checked constant (#1057).
- **BREAKING**: The hidden `Inquiry::decoder_for_profile` hook returns a
  `Result`. Profile-bound built-in and derived inquiries reject a target
  missing the required decoding facts before encoding and I/O (#1050).

- Release publication uses software, source, tag and package-provenance gates.
  Hardware smoke checks are optional and private; publishing device inventories,
  firmware details, transcripts or a hardware sign-off record is no longer
  required. This supersedes the public hardware-record requirements from
  #753/#795 (#1008).

- Halt preparation and control-reserve sizing share one source- and
  value-validated STOP path per axis. Profile construction verifies granted
  paths before relying on their reserved admission capacity (#999).

- Engine admission retains its validated nonzero capacity and uses ordinary
  admission as the sole inquiry count bound. The separate internal inquiry-only
  limit was never configurable through a session; raw payload-overlap exclusion
  remains authoritative (#997).

- **BREAKING** (#993): `ConnectionFailed` exposes the original `io::Error`
  directly from `std::error::Error::source`, including name-resolution failures
  on blocking, Tokio and smol. Its public `source: Arc<io::Error>` field remains
  available; source-chain consumers downcast to `io::Error`. Over-reported
  transport reads return `BufferTooSmall` with reported and available byte
  counts and still terminate stream sessions.

- Typed-support discovery and validation derive parent domains from the noun
  gates. Documentation derives each marker's area from its owning noun and
  groups related markers together, using one title for white balance, pan/tilt,
  motion sync and every other noun (#990, #1000).

- Owners retain immutable session facts separately from live engine tuning,
  record cancellation intent only after acceptance, and use the validated
  session write timeout for blocking writes and Sony startup reset (#986).

- Blocking owners continue to ready boundary lanes and engine deadlines after
  an idle read exhausts its timeout, including 1 ms timeouts, so admission,
  controls and `close()` remain live with silent transports (#979).

- **BREAKING** (#988): `Envelope` retains framing and construction only. The
  unused `extract_response` and `extract_with_meta` methods are removed; sessions
  own reply parsing. Sony framing and owner parsing use one payload rule and
  malformed replies remain allocation-free Copy verdicts.

- Async connect steps, transport reads/writes and executor timeouts share an
  operation-first deadline race: a completed operation wins when the deadline
  is also ready, consistently across Tokio, smol and manual-clock executors (#982).

- Sony correlation retains one request sequence and one cancellation sequence;
  retries reuse the request slot. Engine pacing derives the shared request floor
  from its two lane timestamps, and raw hold extension uses one mode dispatch
  (#985).

- Serial Address Set reports missing registered cameras through
  `CameraNotAddressed { port, camera, addressed }` and over-long chains through
  `SerialChainTooLong { port, reported }`. Both classify as `InvalidParameter`
  and are distinct from a serial device's I/O failure (#987).

- Endpoint parsing rejects legacy numeric IPv4 spellings, including leading
  zeros, short forms and hexadecimal addresses, before DNS or socket creation.
  Inputs such as `192.168.1.010` now return `InvalidAddress` instead of risking
  connection to a different camera (#981).

- Pan/tilt fine-speed prerequisites follow the profile's variable-speed fact
  across coordinate formats. Profile construction and deserialization reject
  speed ranges above the standard maximum unless variable modes and the typed
  speed-mode setter are supported; the current confirmed mode remains
  authoritative at write time (#983).

- Terminal and admission-rejection delivery release ordinary and urgent
  admission capacity before waking the caller, so immediate sequential
  resubmission and settlement polling cannot fail because the previous request
  still holds its slot (#980, #1003).

- **BREAKING** (#984): Profile and operational-tuning socket capacities use
  `types::CommandSocketCount` (`ONE` or `TWO`) throughout the runtime. Persisted
  capacity remains numeric; values outside 1–2 fail during deserialization.

- **BREAKING** (#971): Session targets, camera registrations, camera views and
  persisted camera configuration use `IndividualCameraId` (1–7). Broadcast
  remains available on raw wire requests through `CameraId`; invalid target
  addresses are rejected by the value type before configuration or I/O.
  `TargetRegistration::new` and `SessionConfig::for_target` return their values
  directly, with no impossible constructor error to handle (#989).

- **BREAKING** Power-status packet selection is a required
  `PowerCaps::status_query` fact. Exported BRC-H900 custom profiles retain their
  extended query, and profile checks and probe reports expose the selected
  dialect. Saved power facts must declare `standard` or `extended` (#966).

- Profile validation rejects gain grants without a gain range, zoom endpoints
  outside the checked position domain, and recall speeds outside the selected
  encoding. Generic VISCA optical normalization uses its sourced `0x4000`
  endpoint (#965).

- Color-temperature conversion uses the profile step table on every path.
  Profile-bound inquiry decoding returns Kelvin directly while raw response
  fields retain wire-step units; the profile-free decoder uses the built-in
  PTZOptics table (#974).

- Source packet checks distinguish pan/tilt STOP from drive and validate exact
  Push AF and menu selectors. The unsourced motion-sync readback is removed;
  custom integrations provide an evidenced inquiry and decoder (#969).

- Motion idle waits require a positive sampling interval before I/O and during
  deserialization. `IdleWait` exposes private fields through getters and
  `with_*` setters. All position-based observations accept replies delivered
  by the owner at the deadline, even when the caller resumes later (#967).

- Targeted operations prepare and cache position-polling inquiries only when
  `settled()` needs them, retaining submission-time tuning across live updates.
  Built-in `Response::parse_with_profile` uses constant registry framing without
  reconstructing an owned profile (#975).

- **BREAKING** (#970): Raw inquiry policies and constructors take
  `request::InquiryRetryClass::{Never, Inquiry}`. Persisted policies and
  downstream inquiries reject command-only retry families before I/O, preserving
  explicit reply-loss retry behavior.

- Built-in typed camera views reuse their validated profile identity and grants
  without allocating; custom profiles retain complete fact comparison (#958).

- Built-in STOP urgency comes from the command ledger. Preset-speed, tally and
  white-balance selectors forward the complete request contract and preserve
  each encoding's state effects, with one validation per noun call (#956).

- Engine write receipts carry their lifecycle proof, and request ordering and
  correlation share the never-reused request identity (#955).

- Integration suites share four test targets while retaining their feature
  selections and independent allocation measurements (#960).

- **BREAKING** (#938): Profile-independent `InquiryData` numeric fields carry
  checked value types. Canonical wire parsers and derived inquiries reject
  out-of-domain replies as `InvalidResponse` protocol errors at decoding,
  consistently with typed camera inquiries. The duplicate
  `InquiryKind::ExposureCompensationPosition` is removed.

- Blocking and async facades share generated camera and Session methods plus
  camera ownership, request admission, tuning, teardown and operation-handle
  documentation contracts (#943, #976).

- Engine decisions append effects into retained owner buffers. After warm-up,
  standard command/frame turns and receive-driven async actor selections reuse
  their storage without heap allocation. Async boundary lanes retain their
  receive hooks across parked turns; per-request observer storage remains
  lifecycle storage. `test-utils` provides an actor selection allocation probe
  alongside its production-turn probes (#942, #1005).

- **BREAKING** (#932): Blocking and async cameras expose the same 248 canonical
  noun methods and 245 request types. Runtime profiles use the normal
  `Camera<AnyProfile>` surface with checks before I/O; the separate `dyn-api`
  feature, erased camera traits, and their CI feature legs are removed.
  Values, requests, operations, configurations, profiles, transports and wire
  parsing each have one canonical topical path.

- **BREAKING** (#932): Connections use inherent constructors, runtime arguments
  come last, and stored configurations have private fields with `with_` setters
  and getters. Errors use named payloads and consistent cancellation spelling.
  Typed cache views use the same property types as setters, and profile grants
  carry explicit selections for concepts with multiple encodings.

- (#933) Support tables and inventories are generated from the live registries
  with the shared `GRAFTON_VISCA_BLESS` helper. Explicit regeneration fails for
  review and is refused in CI. The contributor guide and central PR checklist
  cover evidence, encoding goldens and promotion of a custom JSON profile;
  profile contributions add data and evidence to the existing API.

- **BREAKING** (#932): Profile facts have one representation. Registry rows
  generate validated `ProfileSpec` values directly; `CompileTimeProfile`
  supplies `TYPED_SUPPORT`, an optional built-in `ID`, and `spec()`. Built-ins
  resolve at runtime through `ProfileId::spec()`, while downstream profiles use
  the same builder. Profile types, IDs and spec types live in `profiles`, with
  word-cased model identifiers and explicit persisted `snake_case` IDs.

- **BREAKING** (#932): Support markers and surfaces use concept names, with
  one marker for each control/inquiry family and a separate inquiry marker only
  where grants differ. Counted iris steps and automatic iris mode have distinct
  grants; preset recall and separate-preset settings have distinct grants.
  Domain markers come from optional record presence, including `MenuCaps`.
  Runtime discovery uses `Capabilities::supports(TypedSupportSurface)` and
  domain records. Static transport markers and runtime compatibility come from
  the registry's single transport block. Existing source evidence and per-model
  packet support are preserved.

- **BREAKING** (#932): Checked scalar values use `#[value]`, and value enums
  use `#[value_enum]`. Both provide the shared comparison/hash, display and
  optional serde/schemars/ts-rs contract. `wire::WireValue` is the single public
  codec; value construction checks the union domain and request preparation
  checks the selected profile's domain.

- **BREAKING** (#932): Value types are symmetric: `RgbGain`/`RgbTuning` cover
  both color channels, `Kelvin` expresses physical color temperature,
  `PresetNumber` and `PresetSpeed` cover shared preset concepts, and
  `WhiteBalanceOffset`, `WideDynamicRangeLevel`, `NdFilterDensity` and
  `PanTiltSpeedMode` use concept names. Preset durations use
  `std::time::Duration` with exact 100 ms steps. `Degrees` is a checked finite
  `f32`. `ExposureTime` accepts a rational shutter time as two unsigned decimal
  `u32` values separated by `/`, with a nonzero denominator and no whitespace
  (#1088). Camera IDs use fallible constructors and `value()` getters. `BrightnessLevel`,
  `ShutterSpeed` and `FocusPosition` now have fallible constructors and typed
  bounds. `UnitInterval` exposes `MIN`/`MAX`. Physical pan/tilt positions use
  `PanTiltPosition`; raw inquiry values use `PanTiltUnits`. New `Speed<T>` and
  `PanTiltSpeed` distinguish profile-selected levels from exact speeds;
  `TallyMode` and `TallyBrightness` describe their complete setting domains.

- Contributor workflow keeps issue reviews and bench records on GitHub issues.
  Public API listings are generated from base and proposed source and uploaded
  with their diff for review; API drift requires a changelog entry. Fuzz starting
  corpora are generated from source recipes instead of tracked binary files.

- Built-in source evidence uses typed catalogue packet patterns. Admission
  performs bounded byte checks, and the wire golden inventory verifies every
  encoder case and selector arm against its exact evidence row (#910).

- Owners sanitize diagnostics where events are produced. Subscriber queues
  carry the public event type directly, request summaries retain only target
  and lane, and the complete per-command event order/count is preserved (#913).

- Engine terminal results and owner observer slots are typed by command or
  inquiry lane. Operation application and cancellation share one verdict,
  ordinary receipt wakes cannot carry cancellation failures, and terminal
  delivery moves outcomes into their typed slots (#903).

- **BREAKING** (#896): Static noun methods use eleven refining support markers
  for focus infinity, preset memory, shared shutter/gain controls, gain limit,
  standard white-balance modes, menu display/enter-return/status, direct shutter
  and standby. The 59 built-in method/profile pairs that were always refused
  now fail to compile; discovery predicts the same admission gate. H900 keeps
  shutter steps/readback but withholds direct values until its table is sourced;
  BRC-300, Nearus and Generic profiles withhold standby. Custom profiles opt
  into the new typed surfaces explicitly; raw requests remain the escape hatch.

- **BREAKING** (#899): Custom transports implement the required shared
  `HasTransportConfig::identity()` descriptor, which fixes kind, send semantics
  and addressing together. `TransportConfig::addressing`, the facade identity
  methods and the `CommandKind` argument to blocking `send_with_timeout` are
  removed. Wrappers forward one descriptor, including serial Address Set bus
  evidence; topology is checked once before configuration or protocol I/O.

- **BREAKING** (#898): `metrics()` supersedes the all-control terminal-error
  rule from #680 and the metrics behavior documented by #851. A concluded
  owner publishes one final terminal snapshot with retained counters and zero
  active/pending requests. It stays identical across subsequent reads and
  shutdown cleanup; dropped-boundary counts cover work dropped before that
  publication. Acting calls retain the exact terminal cause and refuse new
  cancellation/control work after termination; an owner that unwinds before
  conclusion still reports `OwnerTerminated` from metrics (#1006).

- Engine retry count, cause and possible effect form one optional history.
  Terminal certainty and state-cache invalidation share one evidence-aware
  rule: transport errors cannot impersonate camera rejection, and earlier
  possible effects survive later rejections (#906).

- Built-in write-only state projections derive their keys and verbs from the
  semantic ledger. Stateful requests require typed value providers, and
  no-effect rows cannot override the generated projection (#911).

- **BREAKING** (#900): `ConnectionClosed` retains `source: Option<Arc<Error>>`
  and `StreamPoisoned` retains `source: Arc<Error>` instead of reason text.
  Their constructors preserve typed causes and normalize existing terminal
  verdicts through context wrappers without nesting. Session recovery and
  certainty classifications are unchanged; termination fan-out shares causes.

- Engine boundaries take the owner-sampled instant explicitly, including halt,
  terminal cleanup and wake planning; no ambient turn timestamp remains (#905).

- **BREAKING** (#874): The owner-only `completion::Settlement<K>` proof is
  crate-private; root `Settlement` remains the public observation outcome.
  Preparation retains validated tuning and nonzero operation identities,
  reads inquiry provenance from one hook, and uses private settlement
  lowering. Selected position inquiries retain their own typed answers.
  Redundant per-request validation, wall-clock reads, mirrored snapshot/axis
  selectors, impossible assertions and zero-to-one identity fallbacks are
  removed.

- Sharpness level/reset/step controls use `HasSharpnessControl`; the separate
  auto/manual register and inquiry require `HasSharpnessMode`. EVI-H100 now
  admits its sourced aperture levels and steps. FR7 retains level/step
  control; both Sony profiles refuse the undocumented shared mode family
  (#878).

- Raw inquiry matching uses decoder-declared payload shape. Disjoint classes
  can be live together and cross unrelated reply debt or skew holds, while
  overlapping and `Unknown` inquiries retain conservative exclusion. Retained
  debts keep their exact declaration; shape overlap is never treated as a
  transitive equivalence (#892).

- Engine deadlines use closed lifecycle-derived actions with checked progress,
  positive timeout intervals and optional retry budgets. Timing validates at
  construction, retuning and admission against the sampled owner clock;
  composed intervals cannot overflow into immediate expiry. Extensions retain
  the latest representable deadline, saturated extensions terminate, and
  ambiguous completion counters saturate. Long profile-derived timing remains
  valid; the one-hour cap stays on explicit retry overrides (#861).

- Serial startup stores operation-specific phases and retries an entire Address
  Set attempt after framing overflow instead of accepting a salvaged suffix.
  An oversized Sony stream frame clears its retained input, so a rejected
  payload cannot be reinterpreted as another encapsulated frame (#891).

- Async and blocking camera cores share one preparation and forwarding
  definition; native owners share one turn-driver definition. The shells
  supply clock reads, cooperative handoff, selection and bounded I/O. Parity
  checks cover expanded core contracts, each native driver's actual macro
  binding, and complete call ordering including write feedback and teardown
  (#865).

- The engine's private entry table updates ready queues, Sony sequence indexes,
  and typed socket ownership with each lifecycle change. Write receipt and raw
  inquiry ownership are derived from entries; queue generations, dispatch-time
  pruning, parallel transmission tracking, and persistent decision scratch are
  removed. Seven-frame dispute decisions stay inline (#859).

- Owner receives use one closed read verdict and one generated fatal I/O-kind
  table, including `InvalidInput`. Retained stream evidence is an infallible
  snapshot; raw and Sony replies decode from borrowed frames into reused
  bounded batch storage without per-receive allocation (#864, #866, #869, #891).

- **BREAKING** (#867): `StateEntry::Set` carries a typed `KnownState`, replacing
  the removed scalar `StateValue` and `StateEntry::Clear`. Known limit clears
  use `PanTiltLimitUpdate::clear`. State keys, variants, and typed accessors
  come from one ledger, and each target retains one inline slot per key;
  map allocation and unreachable cache eviction are removed.

- **BREAKING** (#879): Runtime capabilities use optional per-domain structs.
  Coordinates, recall axes, RGB pairs, preset names and standby facts live in
  their owning domain; redundant presence flags, degree bounds, zoom starts,
  completion copies and typed-bit copies are removed. Readable presence queries
  are derived methods. Runtime builder domain setters take complete domain
  values, focus uses an ordered range plus its near endpoint, and shared gain
  is optional. Profile defaults use `IndividualCameraId` (`1..=7`) without a
  fallback; `SessionConfig::new` selects that proven default. Regenerate persisted
  flat profiles. Target mounts select declared tilt ranges, and one checked
  coordinate conversion enforces exact or documented whole-degree endpoints.

- **BREAKING** (#878): Unsourced built-in inquiries and legacy decode-only
  response kinds are removed, including combined tally, defog and iris
  auto/manual status. Custom requests and decoders remain the explicit path
  for caller-owned protocol extensions. Built-in inquiry admission resolves exact
  source/model facts before encoding, and BRC-H900 power status uses its
  documented extended query category. Every built-in command also carries a
  source and checks its encoded register/selector before admission. Unsupported
  Sony grants and orphan value types are withdrawn; FR7 core ranges, EVI focus
  orientation and the generic tilt-speed ceiling follow their model sources.
  Unverified PTZOptics focus orientation is explicit; normalized physical
  conversion reports an unsupported feature while raw positioning remains
  available. Typed support uses a checked inline `u128` capacity for the
  expanded vendor vocabulary. Test inventories and downstream compile
  contracts follow the sourced surface; sharpness-position decoding remains
  covered through its canonical response kind.

- **BREAKING** (#891): `FrameMeta` is `Raw` or `Sony { sequence }`, with a
  `sequence()` projection. Sealed envelopes expose their exact `Envelope::KIND`
  in place of a sequence-support boolean. Sony replay identity is explicit and
  raw framing has no Sony-sequence input. One shared session authority binds
  concrete encoder plans and constructs the matching receive framer; the adapter
  no longer stores an independent write mode or checks impossible cross-pairs.

- **BREAKING** (#872): Settlement tuning must cover each built-in targeted
  retry budget. Default `settled()` waits use the larger of the override and
  the request retry budget; `settled_with_timeout` remains an exact bound.
  Movement observations derive both snapshot budgets from their prepared
  inquiries and pacing, superseding the fixed 30-second budget shipped in #781.

- Paused blocking and smol scenarios run only in virtual-time `test-utils`
  legs. The canonical matrix adds separate Tokio and smol toolkit legs and
  checks scenario placement; contributor docs use its command inventory (#887).

- Scripted async transports require only `Executor`, and their default
  `Immediate` form is a usable transport. Dynamic response functions use `Arc`
  so cloning preserves behavior. Blocking scripted transports can wait on a
  `ManualClock` with `on_clock` (#885).

- **BREAKING** (#866): Custom `Executor` implementations provide an associated
  resettable `Timer` and an absolute-deadline `timer` factory. Tokio and smol
  timers retain their allocation across resets and use the executor clock.
  `ManualClockExecutor` uses an owned `ManualClockTimer` that updates its
  virtual registration in place on reset and retains its slot after completion
  until the timer is dropped. Its wake batch keeps up to four timer wakes
  inline and spills only for larger fanout. Allocation checks cover pending
  resets, immediate wakes and rearming completed timers on
  `ManualClockExecutor::local`; an actual local actor keeps its four factories
  across command, control and idle turns, including the `async,test-utils`
  feature set with no Tokio or smol features. Async
  owners retain four pinned timers for read bounds, engine/release wakes,
  receive pacing and write bounds; turns reset them without constructing
  another timer future.

- Blocking and Tokio TCP read directly into the supplied receive slice, without
  a hidden read-ahead buffer. A receive leaves unrequested bytes in the kernel,
  and blocking TCP uses one socket handle for reads and writes (#866).

- **BREAKING** (#877): ND metadata exposes only the implemented `None` and
  `Variable` modes. Unsourced fixed/stepped variants, step-count facts and
  helpers are removed. Profile validation refuses preset speeds outside the
  typed domain and tally refinements without typed tally permission.

- **BREAKING** (#876): Custom compile-time profiles must declare inquiry support,
  socket cancellation support, and the maximum focus speed. Optional direct
  zoom, variable zoom, and focus near-limit inquiry permissions default to false.
  Serial construction checks its transport declaration at compile time, and
  custom-profile validation checks the selected transport before opening it.

- **BREAKING** (#893): Target registrations keep canonical profiles separate
  from installation data. FR7 uses desktop/ceiling tilt limits and signed
  twenty-bit positions at 235.9 units per degree. The public API remains
  right-positive: pan `+170°` encodes `F6359`, and `−170°` encodes `09CA7`.
  This explicitly corrects the original #893 vendor-angle examples; raw codec
  signs are unchanged (`+40103` is `09CA7`). Position constructors capture intent.
  Preparation validates and encodes it against the selected target. FR7 speeds extend
  to 50; above 24, an immutable dispatch prerequisite requires session-confirmed
  Extended step mode. The owner rechecks that cache before every attempt;
  unknown, normal or invalidated mode refuses the write while STOP remains
  available.

- Both facade preludes share one export list, including `CameraSession`,
  metrics, session status and motion synchronization mode (#883).

- Request preparation writes directly into owned inline storage. Engine admission
  and reusable polling templates share the inert message only when needed;
  ordinary preparation no longer allocates an `Arc` or copies a scratch frame.
  Profile-aware pan/tilt inquiry decoders also store their canonical decoding
  facts inline, including when cloned (#866).

- **BREAKING** (#868): D28 supersedes #783 (D20 item 5): `Error::recovery()`
  replaces `is_retryable()` and `suggested_retry_delay()` with one exhaustive
  verdict and its resubmission delay. ACKs and cancellation-attempt failures
  ask callers to wait; uncertain effects require reconciliation. Deliberately
  superseded settlement observations return `Abandon`; only actual caller
  deadlines become query timeouts. `InquiryFailed` retains every terminal
  inquiry cause with effect-free certainty, including custom-transport errors.
  Checked recovery tables cover every public error variant.

- **BREAKING** (#869): `TransportError` retains its typed cause in
  `source: Arc<Error>` instead of a diagnostic string. Construct it with
  `Error::transport_error(cause)`, which preserves OS error chains and request
  certainty while classifying the failure as one operation on a usable session.
  `TransmissionNotSent` separately records a zero-byte attempt while retaining
  any logical uncertainty from an earlier write.

- **BREAKING** (#882): Command values have one typed spelling per wire value.
  ND stop conversion rounds to the nearest quarter stop; Sony FR7 direct-menu
  controls take `DirectMenuTarget` and `MenuButton`. Noise reduction uses
  `Off | Level(nonzero)` for commands and inquiry readback, with per-value
  ledger rows. `PictureEffectMode::Unknown` carries a validated
  `UnknownPictureEffect` that excludes known codes, including in persisted data.

- **BREAKING** (#873): `Request::MAX_SIZE` is an upper bound; preparation encodes
  once and uses the length returned by `write_into`. `Request::encoded_size` is
  removed. Oversized raw input returns `InvalidRequest` with kind
  `InvalidParameter`, rather than the inbound `ResponseTooLarge` protocol error.

- Owner terminal observations read the protocol engine's exact retained
  verdict directly; mirrored owner error state and independent write-failure
  poison formatting are removed. Raw release proofs and fault runs use closed
  states; redundant permit, observer, halt-deadline and staged-sequence flags
  are removed. Handle-side shutdown acceptance and the terminal verdict share
  one closed lifecycle state behind one mutex (#864, #904).

- **BREAKING** (#863): `MetricsSnapshot::dropped_diagnostics` is replaced by
  `dropped_staged_diagnostics`, counting only pre-admission staging overflow.
  `dropped_applied_events` and unused applied-state subscriptions are removed.
  Diagnostic history is no longer retained; subscriber queue loss remains
  `dropped_diagnostic_events`. Control requests have their own bounded queue.

- Blocking owner re-entry returns `InvalidState` for calls that would wait on
  the worker. This supersedes the rc.1 `TransportBusy` re-entry rule removed
  by #780; self-`close` still requests shutdown and leaves joining to an
  external caller (#862).

- UDP connections deterministically select the first IPv4 address of a
  dual-family hostname, while numeric addresses and single-family names retain
  their family. Socket setup failures on UDP and TCP now consistently return
  `ConnectionFailed` with the endpoint and original socket error; budget expiry
  remains a session timeout (#890).

- **BREAKING** (#880): `power().state()` and `PowerInquiry` return `PowerStatus`
  (`On`, `Standby`, `CircuitError`) rather than a boolean. A documented internal
  power circuit error is a status value; `is_on()` provides a boolean view.
  The unused `capabilities::power::PowerState` is removed. Public response
  parsers preserve network-change notifications as `Response::NetworkChange`;
  `into_result()` rejects them as `UnexpectedResponseType` because they do not
  complete a command.

- **BREAKING** (#871): Static typed noun methods require a matching runtime
  typed-support bit for every profile marker at compile time. Commands and
  inquiries enforce the same generated noun-row capability gate before value
  validation, so a new built-in request cannot omit its runtime gate.

- **BREAKING** (#875): Persisted profile facts and operational tuning refuse
  unknown keys. The profile JSON Schema requires every current key, retains
  explicit `null` for absent optional facts, and closes nested objects.
  Standalone `ProfileTiming` deserialization enforces builder validation.
  Structural and semantic profile-load refusals retain their field context
  and one complete regeneration instruction, preserving a model-specific
  constructor when the builder already supplies it.

- **BREAKING** (#829): The minimum supported Rust version is now 1.98 (was 1.88 in
  2.0.0-rc.3). The project builds and tests on one stable toolchain, 1.98.0;
  CI no longer runs a separate MSRV job or Miri.

- **BREAKING** (#830): With no facade feature (`--no-default-features`, or only
  `serde`, `schemars`, `ts-rs` or `test-utils`) the crate now compiles only the domain vocabulary:
  the protocol engine, the owner and request preparation are no longer built.
  `StateCache` is available with `blocking` or `async`, alongside the
  sessions that expose it.

- **BREAKING** (#839): `menu().navigate()` returns an applied-only pan/tilt
  operation handle on blocking, async and dynamic cameras. Navigation is now
  tracked and fenced by halt; with the on-screen menu closed it is continuous
  physical movement and needs an explicit pan/tilt STOP.

- **BREAKING** (#881): `ViscaInquiry` uses the canonical built-in inquiry table
  and profile framing. Omit `parser` for built-in replies; `Custom` with
  `parse_with` is the only selector. Removed selectors and their `field`,
  `value_type` and `convention` keys are rejected with replacement guidance.
  `new_u8` rejects overflow rather than truncating, and `typed_response` paths
  resolve exactly as written in the deriving scope. Duplicate attributes and
  terminator bytes in opcode/subcode remain compile errors (#846).

- **BREAKING** (#844): Typed image inquiries separate sourced vertical
  `image().flip()` (`09 04 66`, returning a boolean) from combined
  `image().flip_mode()` (`09 04 A4`, returning `ImageFlipMode` and requiring
  `HasCombinedImageFlip`). Ten unsourced typed inquiry families are removed.
  FR7 ND readback uses `09 7E 04 42` and returns
  `NdFilterDensity` variable density, replacing a discrete preset position.

- **BREAKING** (#845): Indexed `Nibbles::{byte, u16_quad, i16_quad}` accessors
  return `Option`; `Nibbles::from_array` and `Payload::assert_nibbles` return
  `Result` and validate all builds. The unsourced `Nibbles4Or8` zoom leniency
  helper is removed.

- **BREAKING** (#860, #874, #909): `InquiryRoute`, `Inquiry::route()` and route
  parameters on raw inquiry constructors are removed: a raw reply carries no
  inquiry identity. Raw requests use infallible `CommandPolicy`, `OperationPolicy`
  and `InquiryPolicy` values. `CommandCategory` excludes inquiry timing;
  operations use `OperationReplyShape`, which excludes `NoReply`; inquiries
  fix both timing and reply protocol. The #679 urgent-lane guarantee is unchanged:
  policies use `SubmissionClass`, which cannot express `Urgent`, instead of
  refusing it at construction. Request constructors validate only wire bytes.

- Engine entries store one closed lifecycle with legal cancellation and attempt
  facts. Both owners complete each immediate write before another input or due
  pass; sending states carry no raced replies or cancellation intent. Active
  lifecycles determine response families, and only command requests carry a
  command reply shape. Retry waiting retains its written attempt for exact
  late Sony acceptance (#836, #858, #860).

- Private per-target state uses one validated individual-camera key and fixed
  seven-slot tables across the engine, ledger, owners and caches. Broadcast
  maintenance stays outside those tables; public target APIs are unchanged
  (#853).

- Settlement plans, owner cancellation intents and admission claims use closed
  internal types instead of contradictory optional fields. Admission and
  cancellation verdicts return synchronously from engine input. Motion
  generations are locked only across admission and stamping; halt builds
  receipts directly without per-STOP reply channels (#854, #902).

### Removed

- The `validate_ae_commands` lab example, which sent hand-framed VISCA bytes
  to hard-coded lab addresses without using the crate (#1082).

- **BREAKING** (#992): Remove the unreachable `Error::ParseError` variant and
  `From<nom::Err<nom::error::Error<&[u8]>>>` conversion, and drop the unused
  `nom` dependency. Reply failures retain their specific format, length and
  value error variants.

- **BREAKING** (#932): Removed metadata traits, their `Profile` supertrait,
  public `*Ext` validation traits and `ValidationError`, blanket domain-marker
  implementations, duplicate capability predicates/grant booleans, and repeated
  transport constants/support helpers. White-balance mode permissions use the
  profile's mode inventory. Explicit range/domain validation returns the
  crate's `Error`; request preparation remains the admission boundary.


- **BREAKING** (#932): Removed `visca_range_type!`, `ViscaValue`, `ViscaEnum`
  and the hidden declaration adapter, per-type public wire-codec methods,
  redundant channel/model value types,
  boolean-only setting enums, percentage/raw unit wrappers, unchecked speed
  conversions, and profile-independent normalization/conversion helpers.
  `ViscaInquiry` remains the inquiry derive; there are no compatibility aliases.

- **BREAKING** (#932): Removed the unsourced `motion_sync().preset()` inquiry
  and its value type. Motion Sync speed remains a profile-checked write; no
  built-in profile gains a new hardware support claim.

- **BREAKING** (#859): `DiagnosticIgnoreReason::StaleQueueTicket` is removed;
  eager private queues cannot produce stale tickets. Other diagnostic reasons
  retain their meaning.

- **BREAKING** (#883): `visca_command!` is crate-internal, superseding the
  downstream macro guidance published in #811. Downstream commands implement
  `Request` or use `raw::Plain`; hidden encoder and parameter-buffer exports
  are removed.

- **BREAKING** (#883): `Runtime::now` is removed. Custom runtime clocks are
  implemented through the single authoritative `Executor::now` hook.

- **BREAKING** (#885): Removed `DeterministicExecutor`, `DeterministicClock`,
  `DeterministicExecutorExt`, `ExecutorExt`, `DetJoin` and the executor-selection
  helpers. Use `ManualClockExecutor::local` and its `run_until` driver instead.

### Fixed

- Motion queries and targeted settlement validate sampled positions against
  the registered pan/tilt mount and axis ranges and the profile's documented
  lens readback domains. An invalid sample fails the observation with the
  original response bytes (#1120, #1135).
- Raw and downstream requests reject standard VISCA command frames declared as
  inquiries, and standard inquiry frames declared as commands or operations,
  before admission (#1121).
- A targeted settlement wait checks for supersession before each position
  inquiry, including between axes, and retains its superseded result. An
  older overlapping write that can affect the camera after the operation's
  own write also supersedes its unfinished polling proof (#1122, #1134).
- Abnormal owner teardown invalidates uncertain cached writes before releasing
  waiters. All external closers share one verdict, and clean shutdown succeeds
  only after the owned transport is released (#1123, #1124).
- Within each priority, commands and inquiries share one ready queue. A retry
  that becomes ready goes behind work already queued at that priority (#1125).
- DNS resolution and socket setup spend one connection timeout across all
  address attempts, using the clock that drives the async runtime's timer (#1126).
- Dropping or timing out a Tokio connect cancels its queued hostname lookup
  and discards any already-running lookup's result (#1153).
- A Sony UDP socket cancel requires proven ownership at dispatch. Overlapping
  commands keep their sequence-based terminals, and a cancel that could target
  the other operation returns `CancellationUnconfirmed` without a cancel write
  (#963, #1145). A socketless Sony ACK reserves command capacity and preserves
  sequence-based completion without guessing a cancellable socket (#1146).
- On Sony transports, only a matching `Command Canceled` response on the
  cancel sequence confirms cancellation. A matching `No Socket` releases the
  socket and keeps the original sequence open through its completion deadline
  (#1149).
- Socketless ACKs on raw transports record acceptance without claiming a
  physical socket. Ordinary writes wait when they would overlap an anonymous
  execution, and an ambiguous terminal cannot settle another command (#1154).
- FR7 pan/tilt drive socket cancellation waits at least 200 ms after the drive
  write. Wire-equivalent raw and downstream drives, STOPs and menu navigation
  share the typed timing rules. After a socket cancel is sent, the 200 ms
  restart interval begins when the matching `Command Canceled` response arrives.
  An inconclusive cancellation blocks later drives on
  that camera with `PanTiltDriveRestartBlocked`, which carries the camera ID
  and failure certainty. Reopening clears the target's drive latch
  (#1127, #1132, #1141, #1147, #1150).
- Exact raw FR7 speed-mode setters update or invalidate the same cached state
  that guards typed extended-speed drives. An earlier setter is ordered ahead
  of a high-speed write, and a typed speed above 24 still requires confirmed
  `Fine50` at each attempt (#1148).
- Sony sequence and message-type errors reach diagnostics independently of
  VISCA request correlation (#1128).
- FR7 and BRC-H900 version inquiries use the Sony device-setting envelope
  (`01 20`), including on retry (#1129).
- Sony read-only built-in inquiries can retry with a fresh sequence within
  the same budget after the first same-sequence replay produces no usable
  reply (#1136).
- Opting in to a Sony sequence reset requires the camera's RESET ACK within
  the configured write timeout before the session opens (#1138).
- Command and inquiry spacing starts when the matched transport write
  returns, including a failed write. Pre-I/O refusals add no spacing (#1131).
- A halt STOP that can still retry stays ahead of later overlapping motion
  on its target. Other axes remain eligible during the retry backoff (#1133).
  On FR7, the zoom halt selects the documented high-resolution STOP when the
  latest continuous drive that may have taken effect uses that family.
  Standard and high-resolution continuous zoom drive frames with a contradictory
  raw reply policy fail before transmission (#1140, #1155).
- Normalized zoom writes and readbacks use the checked capability range and
  its shared rounding rule. Normalization rounds the exact integer ratio to
  the nearest `f32`. Denormalization rounds the exact interpolated value to the
  nearest integer, with halves away from zero (#1139, #1152).

- An applied or cancellation wait that observes a late terminal returns
  `ObservationTimeout`. A fresh wait on that handle can recover the terminal
  result (#1107).
- State-cache setters for the same setting and camera send in admission order,
  including through retries and socket reassignment. Other settings and cameras
  keep their independent scheduling. Extended pan/tilt speeds wait for a
  pending speed-mode write on the same camera, and the owner checks for
  confirmed `Fine50` at the drive's write, including retries (#1108, #1114).
- A Sony byte stream delivers complete replies preceding a framing failure in
  the same read. Underlying command outcomes and confirmed state now agree
  across read boundaries (#1109).
- The owner applies buffered replies from a read before sending a pending
  socket cancellation. A completion or socket reassignment in that read
  suppresses the cancellation write. The camera's response window starts when
  a successful cancellation write returns (#1113, #1118).
- Every complete stream reply uses the timestamp of the read that finished it,
  including replies processed in a later batch. A reply at its deadline still
  wins regardless of its position in that read (#1115).
- Raw stream framing searches for each frame's terminator in linear time
  across fragmented reads (#1117).

- Raw stream correlation keeps a waiting command's possible rejection out of
  another command's disputed ACK follow when the camera may omit completion
  sockets (#1069).
- Raw streams release stale socket holds once the camera provably owes no
  terminal, allowing later commands to recover even when the camera omits
  socket nibbles from both ACKs and completions (#1070).

- Serial startup reserves the I/F Clear settle before writing. A successful
  broadcast always settles, while a write failure retains its original
  certainty and recovery advice (#1084).

- A cancelling command moving into cancellation resolution no longer emits a
  completion deadline expiry or increments `completion_timeouts` for that
  transition (#1074).

- Raw streams keep a tracked rejection dispute intact when a socket-naming
  camera sends an older command's late error. Once a command's own
  socket-naming terminal arrives, its outstanding cancellation no longer
  intercepts a subsequent STOP rejection (#1062).
- Raw streams retain possible socket occupancy when a dropped completion
  could have freed a live socket. A later socketless ACK holds the possible
  sockets without assigning one to the wrong command. A `NoReply` hold
  allows socketless completions to reach the usual holder rules (#1063).
- Dropping an async halt before the owner accepts it leaves later motion
  eligible and reports each prepared STOP as a pre-admission rejection.
  Halts submitted after an accepted shutdown are rejected at the handle (#1037).
- If an operation ends during cancellation, `cancel()` reports its terminal
  outcome. A camera error after ACK retains its unconfirmed recovery guidance
  and the camera's error as its source (#1036).
- Custom profiles with one-speed pan/tilt positioning require an overlapping
  pan and tilt speed range. Coarse absolute and relative moves use the
  validated shared range (#1040).

- Sony EVI-H100 admits its documented −20° and +90° tilt endpoints and
  preserves their sourced wire words. Degree inquiries and confirmed limits
  return endpoint positions that can be sent back to the same camera.
  Regenerate saved EVI-H100 profile specs to use the corrected endpoint
  quantization (#1045, #1110).

- Extending a disputed raw-stream ACK deadline emits a phase transition.
  If the extended deadline expires, it emits one `DeadlineExpired` and
  increments `ack_timeouts` once (#1067).
- Zero-spacing cancellation finishes every staged write before running due work
  or dispatching a ready retry. Both owners preserve write and stream-ledger
  order; the input-boundary audit includes cancellation writes (#1021).
- Dropping a Tokio session connect future aborts its selected-runtime connector
  instead of leaving it dialing. Async session opening returns the published
  terminal error when the executor drops the actor during spawning (#1024).
- Socket-cancel support comes solely from the registered target, so the public
  owner-turn probe works on every built-in profile, including PTZOptics (#1025).
- Buffered partial frames no longer let eager idle or transient-fault receives
  starve command deadlines, controls or shutdown. Failed raw-release probes
  retain their escalating pause, and malformed or discarded input spends the
  release fairness budget on both owner shells (#1020).
- Blocking TCP writes on Unix retain an OS `TimedOut` as the `StreamPoisoned`
  source, matching Tokio and smol. Blocking UDP receives honour their full
  precise read budget after an early idle result (#1014).
- Generated integer scalar JSON Schemas describe their checked bounds and sparse
  membership while preserving scalar metadata and named references. Biased
  values retain their serialized semantic units (#1010).
- Integer capability-range denormalization stays within the declared inclusive
  bounds, including large `i32` singleton ranges, and preserves exact endpoints
  and nearest-integer rounding with halves away from zero (#1011).
- `OperationalTuning::with_retry_budget`, `with_initial_retry_backoff` and
  `with_maximum_retry_backoff` may each be set on their own at session open
  or when retuning. The resulting initial backoff must fit the effective
  ceiling and budget, and each override must meet its own floor (#1041).
- Generated floating-point scalar JSON Schemas use canonical JSON decimals for
  checked bounds and enumerate distinct values for sparse domains (#1057).

- Pre-ACK cancellation retains the later of the original ACK deadline and the
  cancellation ambiguity deadline on raw datagram, raw stream and Sony sessions,
  so a slow in-window ACK still triggers socket cancellation (#978).

- Blocking reads retry signal interruptions and early idle results within
  their original precise deadline, including UDP receives. Serial device
  timeouts round up to whole milliseconds, preventing macOS/BSD idle reads
  from escalating receive pauses. Serial startup treats zero-byte reads as
  immediate EOF, and zero-byte timed serial writes report a timeout
  consistently with stalled async writes (#973, #1002).

- TCP sockets apply TTL, nodelay and keepalive before the handshake on blocking,
  Tokio and smol sessions. A socket-option failure tries the next resolved
  address within the same connection budget (#972).

- Failed datagram writes retain the same certainty and correlation protection
  inside and after the retry budget. Raw commands require reconciliation and
  hold late replies away from successors; Sony commands preserve the transport
  cause in `RequestUnconfirmed`, and raw inquiries retain their reply-skew hold
  (#968).

- Sony retry exhaustion, budget expiry and cancellation retain uncertainty from
  an earlier lost ACK even after a later camera rejection. Terminal failures
  preserve their exact cause in `RequestUnconfirmed` and require reconciliation;
  cancelling during retry waiting never falsely confirms cancellation (#962).

- Async command, inquiry and operation futures abandoned before admission never
  write their queued request, including behind raw-release gates. Their permits
  return and admission rejections are counted separately from dropped operation
  observers; dropping after admission remains observation-only detachment (#964).

- Raw stream disputes retire individual members of merged STOP debt runs, and
  socketless disputed ACKs retain executing-socket evidence, preventing later
  replies from being assigned to unrelated requests. Completion learning keeps
  ambiguity counts within their learning state, so a socketless ACK has the
  same verdict whether preceding named completion evidence arrives in the same
  read or an earlier one. Newly attributed completion-only outcomes are delivered
  in the teaching frame, keeping terminal and ACK diagnostic order stable across
  receive splits (#950, #998).

- Strict raw sessions poison on camera-proven stale socket ownership, including
  owed or disputed ACKs and late cancellation replies. Live operations receive
  the same `StreamPoisoned` cause (#951).

- Blocking diagnostic receives from their session's transport callbacks fail
  immediately with `InvalidState`, keeping the owner available for STOPs and
  shutdown (#952).

- Unsupported multi-target IP registries fail before DNS or socket I/O. Custom
  and persisted profiles reject inquiry-only grants without inquiry support
  (#953).

- Undecodable Sony headers terminate streams immediately and are counted and
  discarded on datagrams. TCP address-attempt errors agree across facades, and
  configured TTL also sets the IPv6 hop limit (#954).

- Halt transactions drive every resulting owner effect and count expired STOP
  admissions in rejection metrics and diagnostics. Construction, preparation
  and retuning share resolved profile timing, retry budgets and the same pacing
  and socket baseline (#957, #1001).

- Custom and persisted profiles may advertise a settlement position inquiry
  only when that inquiry's capability gate permits it. In particular, IRIS
  settlement requires the `Iris` grant; invalid specs are rejected during
  validation rather than when a settling operation prepares its query (#937).

- Malformed-frame diagnostics retain every discarded frame when a later
  framing failure terminates the same receive batch (#941).

- Gain-limit commands accept all documented nibble values, including `0x8..=0xF`,
  on PTZOptics G2, G3 and 30X. Admission uses the gain-limit register domain
  independently of the separate gain-level range (#897).

- Zoom and focus drive wrappers select the exact semantic/source row for
  standard and variable movement in each direction. Source checks no longer
  mistake Wide/Near or variable commands for standard Tele/Far commands
  (#878).

- A write-only cache key becomes `Unknown` before its terminal observation when
  a written attempt may have changed the camera without confirmation. Prior
  uncertain attempts count even when a retry is refused before I/O; unwritten
  requests and conclusive pre-ACK rejections preserve the known value (#867).

- Owner writes distinguish refusal before I/O from a failed physical send.
  Unsent requests do not increment write counters or poison streams; their
  terminal certainty preserves any earlier possibly effective attempt. Every
  datagram OS send error keeps its source while reporting `Transport`, and
  async write deadline expiry returns `Timeout { Session, Unconfirmed }`,
  restoring the timeout distinction fixed in #469 (#869).

- Variable-ND helper validation uses the request value's `00..14` hexadecimal
  domain; discovery, profile validation and request gates agree (#877).

- Custom blocking transports cannot deadlock their owner by calling session
  controls, submitting requests, halting, cancelling or waiting for operations
  from inside a read or write. Refused callbacks leave the worker available
  for external close and transport teardown (#862).

- `ViscaSocket::from_protocol_byte` (#889) now accepts exactly the documented
  addressing/cancel bytes `01`, `02`, `21`, and `22`, rejecting unrelated high
  nibbles such as `41` instead of silently masking them.

- Contributor and release checks (#886) now require unique production error
  constructors and verify the specific rejection reason in release self-tests.

- Requests that exceed the selected profile's supported envelope payload
  capacity fail before owner admission or I/O. Sony framing accommodates
  documented seventeen-byte FR7 position commands; other Sony profiles retain
  their supported sixteen-byte capacity (#869, #893).

- Relative pan/tilt moves validate against the full reachable span and encode
  signed offsets without an unsigned-centered absolute bias (#870). Position
  framing shares per-axis word widths, including FR7 five-nibble pan and tilt;
  BRC-300 movement retains its single speed. Profile-aware golden cases pin
  mount endpoints, relative spans and the raw/public sign distinction
  (#893, #882). Quantized start/end positions preserve exact relative unit
  differences; independently rounded continuous endpoints may differ by one
  wire unit (#870).

- Scripted auto-response helpers answer every send, and signalled shutdown
  deterministically wins over a queued reply (#885).

- Simulator inquiries reflect completed commands independently for each camera;
  cancelled commands apply nothing. Negative standard pan/tilt positions now
  encode as their signed two's-complement words (#888).

- Raw completion-only commands refuse cancellation with `NotSupported` after a
  successful write and retain their own completion deadline. Unconfirmed raw
  cancellation terminals retain a future hold with the correct phase scope,
  preventing late replies from applying a successor (#835).

- Strictly late correlated frames retire their owner before accounting the
  evidence. Late exact-sequence Sony ACKs and completions cancel pending
  retries, preventing an accepted movement from being written twice; late
  raw socketless completions release their retired owner's hold instead of
  stranding subsequent commands. Ambiguous socketless terminals retain bounded
  candidate evidence and resolve only when their count proves every candidate
  ended. A successful stream write remains owed when its result outlives the
  total budget (#837, #858).

- Owner receive pacing preserves input already available at a response or
  release deadline. Only eager idle reads gain an extra pause; full-timeout
  reads stay receive-first. Staging a write clears a fault pause; successful
  write feedback resets idle escalation (#838).

- Awaiting `SmolExecutor` and `SmolRuntime` joins now retains the receive future
  and its waker across polls. Dropping a join still detaches the task (#840).

- `StillLive` timeouts return `Recovery::WaitAgain`. Cached cancellation
  observation failures preserve their cause and ask callers to observe again
  while the session remains usable, rather than replay the cancellation.
  Canonical operation/session outcomes retain their exact variant and context;
  recovery distinguishes waiting, conclusive failure and uncertain effects
  (#841).

- Retry and observer budgets cover a full ACK-plus-completion attempt under a
  longer valid ACK override, so healthy executing commands are not ended by a
  completion-only budget calculation. Untuned built-in budgets are unchanged
  (#842).

- Windows UDP port-unreachable receives (`WSAECONNRESET`) are transient faults
  rather than session death. Stream connection resets remain fatal (#843).

- Socket options, buffer limits, and admission/reserve/ledger arithmetic are
  validated before I/O. Keepalive values use whole seconds in `1..=32767`,
  TTL uses `1..=255`, receive buffers are at most 65,535 bytes, and configured
  `max_buffer_size` is at most 1,048,576 bytes (#847).

- Oversized raw stream frames ending in `FF` are counted and discarded while
  the session keeps running. Cumulative retention overflow and an oversized
  Sony declaration remain terminal. The retention bound is consistently
  documented as `max_buffer_size + recv_buffer_size` (#848).

- Direct IP connectors reject serial addressing before socket creation;
  blocking stream reads handle zero and unrepresentable timeout budgets
  consistently, and Address Set immediately reports a chain longer than seven
  cameras (#849).

- `test-utils` simulator options now schedule deterministic ACK/execution
  delays, busy responses, jitter, and dropped datagram replies through real
  sessions. Socket cancellation, unknown inquiries, reply sources, and
  per-camera socket bounds follow VISCA. Construction needs no runtime, and
  the lazy response task stops when the last clone drops (#850).

- Diagnostic subscriptions preserve the owner's terminal cause. Owner panics
  report nonretryable `OwnerTerminated`, which requires a new session;
  subscriber exhaustion reports `DiagnosticSubscriberLimit`. `pending`
  counts queued and retained admissions (#851, #852).

- Reply decoders reject nonzero padding and undocumented eight-nibble zoom
  payloads, and report camera-side numeric range failures as protocol errors.
  Supported focus conversions round through profile ranges, and floating-point input
  errors retain the exact value (#845).

- Persisted profiles reject missing optional-fact keys with the regeneration
  instruction while accepting explicit `null`. Dynamic typed noun refinements
  retain their header gate, preventing tally refinements from bypassing
  `HasTally` (#855).

- Engine invariant auditing checks terminated-session emptiness, both Sony
  sequence indexes with retained retry evidence, and inquiry/transmission/
  dispute bounds; intentionally corrupted states prove the new checks (#856).

## [2.0.0-rc.3] - 2026-10-07

Hardware status: checklist rows HW-01, HW-04 and HW-05 passed on a PTZOptics
G2 bench (PT30X-NDI G2, PT20X-NDI G2 and PT12X-NDI G2; firmware in
`docs/hardware_release_checklist.md`) over Raw VISCA TCP and UDP. Raw serial
and Sony UDP are implemented and covered by software tests but are not verified
on hardware; both are accepted known limitations.

### Changed

- **BREAKING** (#788): Freeze extensible public configuration, diagnostic, error and
  transport payloads with `#[non_exhaustive]`; expose narrow constructors for
  external adapters and parsers. Use constructors or Default plus field
  assignments, partial named patterns (`..`), and wildcard registry matches.
  Fixed wire/value records and command payloads remain exhaustive. `ViscaEnum`
  error types named `Error` now use the `invalid_response` constructor convention
  while other custom error types retain `From<String>`.
- **BREAKING** (#779): `stop_all_motion()` returns `HaltReport` with an
  independent result for each supported axis. One owner halt fences older
  declared queued motion and retries, then admits STOPs under one end-to-end
  deadline while respecting protocol gates. Motion the fence suppresses fails
  with the new `Error::MotionSuperseded { axes, context }`, whose
  `FailureContext` is `NotAccepted` when the superseded motion was never
  written and `Unconfirmed` only when an earlier attempt may have taken effect
  (#795). Custom plain/raw commands can declare their motion axes without
  gaining STOP priority (D21).
- **BREAKING** (#782): targeted `settled*` waits return `Settlement`
  evidence (D23, revising #542's settlement contract). Stable-sample evidence reports
  its axes, window, and tolerance; it does not prove arrival at an endpoint. A
  later conflicting admission supersedes an unfinished polled observation with
  the new `Error::SettlementSuperseded`. A polling failure is the new
  `Error::SettlementObservationFailed`, which retains the inquiry cause while
  reporting `Observation/Unconfirmed` for the applied move, so it cannot
  authorize replay of that move (#783). Established cached evidence and exact
  profile-declared completion remain valid.
- **BREAKING** (#781, #813, #815, #816, #828): motion observation has one
  shape on every facade. `motion().is_moving(MotionQuery)` replaces the
  no-argument `is_moving` and `is_moving_axes` on the blocking, async and
  `Dyn*` surfaces; `MotionQuery::default()` is the former no-argument form.
  `BlockingDynSessionCamera::{stop_all_motion, is_moving, wait_until_idle}` are
  replaced by `motion()`, which returns the same `blocking::MotionAccessor` a
  typed blocking camera returns, and `blocking::MotionAccessor` and the async
  `MotionAccessor` lose their profile type parameter (`MotionAccessor<'_>`).
  `is_moving` observes over an explicit window instead of comparing two
  back-to-back snapshots: `MotionQuery` gains a public `window` field (default
  `MotionQuery::DEFAULT_WINDOW`, 100 ms) and `with_window`, and the second
  snapshot starts only once that window has elapsed on the owner clock after
  the first was received, so `false` means "no movement detected over at least
  `window`". A zero window is rejected with `Error::InvalidParameter` before
  any inquiry. The single observation deadline covers the window plus the
  30 s inquiry budget, and a window that cannot elapse before it returns
  `Error::Timeout` rather than `false`. Each call takes at least `window`.
  `MotionQuery` and `IdleWait` are `#[non_exhaustive]` (D22, D27): their
  fields stay readable, but they are built with `new`, `Default`, `From`, the
  `for_*` presets and the `with_*` methods instead of struct literals.
  `wait_until_idle` behavior is unchanged.
- **BREAKING** (#777): Operation waits borrow the handle instead of
  consuming it. `applied`, `settled`, `cancel`, and their `_with_timeout`
  forms take `&mut self` on the async, blocking, and dynamic handles, and the
  handle caches the authoritative results it observes:
  - a wait that times out, or is dropped as the losing branch of a `select!`,
    ends only that wait, and the handle can wait again;
  - outcomes are classified by the owner clock at delivery: one delivered
    before or exactly at the observer deadline satisfies that wait, and a later
    one stays cached for a subsequent wait, so a timely cancellation failure is
    not hidden by a late original completion (#783);
  - `settled` after `applied` continues from the cached application, and a
    repeated wait answers from the cache;
  - `cancel` waits for the cancellation's conclusion and returns
    `CancellationOutcome` directly. It is one idempotent intent per handle: a
    repeated `cancel`, including after a timeout, observes the first intent
    and never writes a second cancellation. Once the outcome is known it
    decides the answer (`Completed`, `Cancelled`, or the operation's error).
    Its default deadline covers the owner's own cancellation resolution. A
    `cancel` that cannot reach a stopped owner answers from an outcome the
    owner delivered before it stopped (D19);
  - a refused cancellation, or one that fails after the owner accepted it, is
    a plain error, and the handle keeps observing the operation's own outcome;
  - `detach` still consumes the handle, and dropping it is still `detach`.

  This replaces the #612 recovery shape (`CancelRejected` carrying the handle
  back) and the consuming lifecycle the #552 exit criteria described.
  `CancellationOutcome` is `#[non_exhaustive]`.
- **BREAKING** (#783): Every timeout says which deadline expired and what is
  known about the request (D20). This refines the #755 failure matrix and the
  #726 public failure model; it does not reverse D8 (#671) and reinstates no
  session poisoning.
  - New `Error::ObservationTimeout { operation }` is returned only when a
    caller's wait on an admitted operation, cancellation, command, or inquiry
    expires while the owner still holds the request. It names the
    `OperationId`, its kind is `ErrorKind::Timeout`, and `is_retryable()` is
    `false`: wait again or reconcile, never resubmit. Previously such waits
    returned `Error::Timeout`, which `is_retryable()` called retryable.
  - `Error::Timeout` becomes `Timeout { context: FailureContext }`. Its
    `FailureStage` says where the deadline was (`PreAdmission`,
    `Observation`, `Terminal`, `CancellationAttempt`, `Session`) and its
    `Certainty` says what is known (`NotAccepted`, `StillLive`,
    `FailedConclusively`, `Unconfirmed`). An admission-deadline expiry stays
    `Timeout`, with `PreAdmission`/`NotAccepted`. An engine terminal timeout
    is `Unconfirmed` for a sent command, `FailedConclusively` for an inquiry,
    and `NotAccepted` for a command never written.
  - `Error::failure_context()` returns the context for every timeout and for
    `UnsequencedCommandUnconfirmed` and `CancellationUnconfirmed`.
    `FailureContext`, `FailureStage`, and `Certainty` are `#[non_exhaustive]`.
  - Custom transports report an expired read or write with
    `Error::io_timeout()`; any `Error::Timeout` from a read still means "no
    data".
  - `is_retryable()` is documented as classifying temporary conditions, not
    replay safety; it is `suggested_retry_delay().is_some()`, with the delay
    chosen per `ErrorKind` (#820).
- **BREAKING** (#778): `SessionConfig::admission_capacity` now bounds
  ordinary requests only (D26). Each registered camera also has a control
  reserve, one admission slot per typed STOP its profile supports
  (pan/tilt, zoom, focus; at most three), that only an urgent typed STOP may
  use. A STOP takes its camera's reserve first and an ordinary slot only when
  the reserve is held, so queued ordinary work can no longer lock a STOP out
  with `RuntimeQueueFull`, and one camera's stops cannot use another's
  reserve. Up to `capacity` plus the reserves can be pending or active at
  once. This extends D10 and D1; it changes no pacing, socket limit, raw
  correlation hold, or in-progress write.
  - New `Error::ControlReserveExhausted { target, reserve }` is returned when
    a STOP finds its camera's reserve and ordinary admission both full. It is
    a `BufferFull`-kind, retryable rejection.
  - `MetricsSnapshot` is `#[non_exhaustive]` and gains
    `control_reserve_admitted` and `control_reserve_rejected`. Construct it
    only through `Session::metrics()`; struct literals outside the crate no
    longer compile.
- **BREAKING** (#780): A blocking session runs its owner on one native
  worker thread (D24). The worker runs the same coordinator, turn logic, and
  engine policy as the async owner, so the blocking facade no longer drives
  the owner on the caller's thread. This revises the "no per-camera
  background workers" invariant and the caller-thread model of #542: each
  blocking session has exactly one worker, started by `Session::open` after
  startup validation, and `close` joins it.
  - Submission means admission, as on async. A returned operation handle
    names an admitted request; a write failure is reported through the
    operation's outcome. Work that cannot be written yet queues instead of
    failing.
  - The blocking `Session`, `Camera<P>`, `CameraSession<P>`, `Operation<K>`,
    and `BlockingDynSessionCamera` own their link to the
    worker instead of borrowing the session, and are `Send + Sync`;
    `Session`, `Camera<P>`, and `BlockingDynSessionCamera` are `Clone`.
    Share them across threads by cloning; a thread waiting on one operation
    never blocks another thread's submit, cancel, or STOP.
  - `blocking::CameraSession::camera()` returns `&Camera<P>`, and the new
    `into_camera()` returns the owned camera, matching the async
    `CameraSession`. `blocking::Camera::profile()`/`capabilities()` and the
    same methods on `BlockingDynSessionCamera` are no longer `const`.
  - `blocking::Session::subscribe_diagnostics(capacity)` returns the same
    `DiagnosticSubscription` as the async facade; its `recv_timeout` waits
    on the calling thread.
  - The worker reads the transport in slices of at most 10 ms, so a STOP,
    cancellation, or `close` reaches the owner within one slice plus any
    in-progress write; the slice bounds one read's contribution to control
    latency, not total latency through queued work and protocol constraints.
    A blocking transport must honour short read timeouts. A transport
    callback that closes its own session requests shutdown and receives
    `InvalidState` instead of waiting for the worker it runs on.
  - Async and blocking owners share one owner shell core, boundary types,
    receipt observation, and transport framing; the coordinator paces
    receive after idle and fault pauses for both.
- **BREAKING** (#804, #828): Every transport receive reports a
  `ReceiveOutcome`. `AsyncTransport::recv_into` is the one required async
  receive and now returns `Result<ReceiveOutcome, Error>`; the
  `recv_into_with_outcome` companion and its exact-fill default are removed.
  `BlockingTransport::recv_into_with_timeout`, `AsyncDatagram::recv` (the old
  `recv_with_outcome`, now required; the byte-count `recv` is removed) and the
  split `TcpReader::recv_into` likewise return `ReceiveOutcome`. Both owners
  classify a read through one rule: an outcome that is not complete is
  discarded as one malformed datagram (a byte stream that reports one ends the
  session); a transport's `Err(Error::ResponseTooLarge)` is no longer a
  special datagram-discard spelling. A custom datagram transport whose read
  fills the buffer and cannot observe truncation reports
  `possibly_truncated`, which the blocking owner now discards exactly as the
  async owner did; such a transport needs `recv_buffer_size` of at least
  `MIN_RECV_BUFFER_SIZE + 1`. Datagram transports skip empty datagrams (zero
  bytes means end of stream). `ReceiveOutcome` is exported in every feature
  configuration and gains `ReceiveOutcome::copy_message`.
- **BREAKING** (#828): `BufferConfig::recv_buffer_size` must be at least
  `BufferConfig::MIN_RECV_BUFFER_SIZE` (24 bytes), the largest valid VISCA
  reply (16 bytes) behind Sony's 8-byte header, so no valid reply can be
  rejected as oversized. The `0` case now reports the same message.
- **BREAKING** (#805): `SessionConfig::with_tuning` is infallible, matching
  `CameraConfig::with_tuning`; `register_target` no longer validates tuning.
  The session policy (tuning against every registered profile, admission
  capacity, Sony sequence reset) is validated exactly once, when a session
  opens, before any transport I/O. A live `Session::set_tuning` update is
  validated on exactly the grounds a session open validates its configured
  tuning on, so a value that opening would have rejected is rejected there too
  and leaves the live tuning untouched. Both configurations share one set of
  policy builders and getters with identical docs, and one Sony-reset
  rejection message ("requires Sony encapsulated profiles").
- **BREAKING** (#805): async `Session::shutdown` and `CameraSession::shutdown`
  are synchronous, like the blocking ones: the request is a non-blocking
  signal, so drop the `.await`.
- **BREAKING** (#805): `DynSessionCamera::from_session` /
  `from_session_target` and `BlockingDynSessionCamera::from_session` /
  `from_session_target` are removed; `Session::camera_dyn` /
  `camera_dyn_for` is the one constructor on both facades. A session's
  single-target selectors no longer have an empty-registry error path: an
  open session always has a validated, non-empty registry.
- **BREAKING** (#805): the async `Operation` prints only its identity under
  `Debug` (`Operation { id: OperationId(..) }`), like the blocking one; it
  previously printed owner and observation internals.
- **BREAKING** (#813, #815, #828): one noun method per operation, on the
  blocking, async and `Dyn*` surfaces. `zoom().set_normalized(position,
  domain)` replaces `set_normalized(UnitInterval)` and
  `set_normalized_in_domain`; `nd_filter().set_value(NdFilterValue)` replaces
  `set_value(u16)` and `set_stops(f32)`, and the range checks move to
  `NdFilterValue::new` / `NdFilterValue::from_stops`.
- **BREAKING** (#828): enabling `dyn-api` without `blocking` or `async` is a
  compile error explaining that it projects the enabled facades' camera
  views; it previously compiled to an empty feature with warnings. The
  feature-matrix script checks the rejection.
- (#815) Accessor, getter and `Dyn*` rustdoc has one text per noun on every
  surface; async accessor lifetimes are named `'view`.
- (#817) The raw request types document their associated policy constants
  as unread fallbacks. `raw::Targeted`'s unread fallback policy constants
  (`<raw::Targeted as Request>::TIMEOUT_CLASS`/`RETRY_CLASS`) now equal
  `raw::AppliedOnly`'s (`Quick`/`Never`); every raw value's policy is the one
  selected at construction, which the instance methods return.
- (#805) `SessionConfig::new`/`for_target` build on `Default`; session target
  selection and lookup errors are produced in one place.
- A `PanTiltLimits` state-cache clear must name a corner, like
  a limit set; a corner-less clear is refused as malformed.
- **BREAKING** (#824): `visca_range_type!` and `#[derive(ViscaValue)]` share one
  generator with one constructor, bounds, accessor and error contract:
  `MIN`/`MAX` are `Self`, `value` is `pub const fn value(self)`, range `new`
  is `const fn` and returns `Error::ParameterOutOfRange` (previously
  `InvalidParameter` from `visca_range_type!`). A range's inner type must be
  `u8`, `u16`, `i8`, `i16` or `i32` and its bounds must satisfy
  `min <= max` (both are compile errors otherwise); a derive without a
  domain is rejected; hex `Display` pads to two digits. `GainLimit`,
  `SharpnessLevel`, `LuminanceLevel`, `ContrastLevel` and `DynamicRangeLevel`
  are declared as ranges, and `ExposureCompensationLevel` is generated
  (gaining `Display`).
- **BREAKING** (#824): every range check reports `ParameterOutOfRange`. The
  remaining hand-written checks — `Sharpness::SetLevel`, the defog,
  broadcast-domain, ND-preset, exposure-compensation and colour-tuning
  inquiry decoders, profile admission of pan/tilt speed and position, zoom,
  focus, iris, exposure, gain, brightness, colour and preset values, and
  `ZoomPosition::normalize_with_max` — report it with the bounds; a shutter
  code outside the profile's table (a set, not a range) remains
  `InvalidParameter`. `Sharpness::SetLevel { value }` holds a
  `SharpnessLevel` instead of a `u8`.
- **BREAKING** (#824): `ViscaInquiry`, `ViscaEnum` and `ViscaValue` share one
  attribute policy: a repeated key is a compile error, VISCA byte literals
  are unsuffixed `0..=255` in any radix, and `#[visca_enum(exhaustive)]` is
  rejected.
- `Error` display text (#824, #828): `ParameterOutOfRange` prints an inclusive
  range (`2..=4`), `Unknown` prints the code as `0x05`, and
  `InquiryNotCancelable` describes the 2.0 behaviour instead of naming
  removed APIs.
- **BREAKING** (#806): one public `FocusSpeed`. `grafton_visca::FocusSpeed`
  (`types::FocusSpeed`) is the type every focus-speed API takes;
  out-of-range values report `ParameterOutOfRange`.
- **BREAKING** (#806): `SetMotionSyncPreset::new(MotionSyncSpeed)` and
  `speed() -> MotionSyncSpeed`; `motion_sync().set_speed` is the setter.
  `InquiryData::Version { info: VersionInfo }` and
  `InquiryData::TallyStatus { state: TallyStatusState }` carry the canonical
  structs.
- **BREAKING** (#808): one degrees↔units conversion per profile geometry.
  `PanTiltExt::degrees_to_{pan,tilt}_units` returns `Option<i32>` and rounds
  half away from zero exactly like request preparation (G2 10.05° is now 145
  units, was 144); `as_degrees_with_profile` returns `PanTiltPositionDeg`;
  `PanTilt::{AbsolutePosition, RelativePosition, LimitSet}` take raw `i16`
  words; all conversions use `f32`.
- **BREAKING** (#808, #828): magnification follows the installed lens.
  `Zoom::OPTICAL_ZOOM_RATIO` / `Capabilities::optical_zoom_ratio` replace the
  per-profile magnification scale; `ZoomScale`, `Capabilities::zoom_scale()`
  and `Capabilities::zoom_scale_for_lens(ratio)` convert between
  magnification and zoom units. Only `PtzOptics30X` fixes its lens; the
  PTZOptics G2 family (12x/20x/30x on one protocol profile) needs the lens
  declared, and an undeclared lens fails with an `InvalidRequest` saying how.
- **BREAKING** (#807, #819): `Fraction` is stored in lowest terms with private
  fields (`new` returns `Option`, equality is value equality);
  `capabilities::ShutterSpeedEntry { exposure: Fraction, value }` replaces
  `capabilities::ShutterSpeed` and `RuntimeShutterSpeed`; `types::ShutterSpeed`
  wraps a `u8` covering the whole `0p 0q` wire field, and each profile's
  shutter table alone decides which codes a camera accepts.
- **BREAKING** (#795): raw VISCA byte streams correlate every frame through one
  write-ordered ledger per camera. Every written request that still owes a
  first answer is an entry in write order, and each frame resolves against
  the oldest entry that could legally have produced it. An answer that
  arrives after its request ended is discarded rather than given to a later
  request, and any later answer from the camera settles older debts. Work
  that can no longer be correlated fails unwritten with
  `Error::InquiryCorrelationLost` / `Error::CommandCorrelationLost`, the
  session is never poisoned for it, and STOPs are never held back: a STOP
  waiting on correlation is written within one ACK plus one ambiguity
  interval (1.5 s on every built-in profile, against a halt budget of at
  least 30 s). A frame that two requests could each have sent binds to
  neither until decisive evidence assigns it, so the requests involved may
  end `UnsequencedCommandUnconfirmed`. The camera assumptions this relies on
  (socket-0 first-answer errors, socket-named execution errors, one first
  answer per request, socket naming in completions learned per session) and
  the cost when a camera violates them are documented in
  `docs/architecture_2_0.md`.
- **BREAKING** (#795): a raw `CompletionOnly` command is exclusive
  on its camera until its completion or rejection arrives; inquiries and
  ordinary commands queue behind it, and one STOP may wait behind it. A
  `NoReply` command no longer holds STOPs; on a stream it waits behind an
  owed command answer and fails `CommandCorrelationLost` once that lane
  latches, and a `CompletionOnly` command behind an unsettled `NoReply` fails
  the same way instead of timing out.
- **BREAKING** (#795): no command is written again after its ACK, on raw and
  Sony envelopes alike. A camera error after an ACK is reported as
  `Error::CommandFailedAfterAck { source }` (`Terminal`/`Unconfirmed`, not
  retryable); a Sony completion timeout after an ACK is an `Unconfirmed`
  timeout instead of a resend. Typed STOPs no longer retry a `0x41` (not
  executable) rejection, and a rejection naming a free socket fails the
  unacknowledged command at once (the PTZOptics G2 rejects focus STOP in
  auto focus this way), so a G2 halt reports focus `CommandNotExecutable`
  promptly instead of after a 0.5 s ACK deadline and 1 s hold.
- **BREAKING** (#797): blocking and Tokio serial share one sans-I/O startup
  state machine. A failed, timed-out or partially written Address Set is
  never resent (a partial broadcast cannot be retracted from the daisy
  chain); exhausted attempts return `MaxRetriesExceeded`; read errors are
  returned unchanged. Ports open exclusively on both facades, so a second
  process now fails to open a held port (Tokio previously opened it
  shared). Blocking serial open failure is `ConnectionFailed` (was
  `TransportError`), serial end-of-stream is `ConnectionClosed`, and serial
  transports report `TransportConfig::for_serial()`. `serial::Config` takes
  one `startup: Startup` (replacing `address_set_on_connect` /
  `if_clear_on_connect`), drops `camera_address`, and defaults to the
  `for_serial()` 5 s timeouts. Startup input is discarded before the
  session sees it.
- **BREAKING** (#798): one IP connect pipeline for every facade. An
  unresolvable host is `InvalidAddress` on blocking, Tokio and smol (async
  was `Io`); exhausting every resolved TCP address gives
  `ConnectionFailed`; `connect_timeout` now bounds blocking DNS (bounded
  helper threads, at most four lookups in flight, waiting for a free slot
  within the deadline) and is shared across resolved addresses so an
  unroutable first address cannot starve the next. `declare_net_transport!`
  is replaced by generic `Tcp<S>` / `Udp<S>`.
- **BREAKING** (#799): `TransportConfig::for_tcp/for_udp/for_serial` are the
  only transport defaults. `Transport::tcp()` / `udp()` reply limits rise
  from 128 bytes to 256 (TCP) and 1024 (UDP), matching every other entry
  point; `CameraConfig::transport_config` uses the supplied config as given
  (a default buffer is no longer treated as unset); `for_udp` / `for_serial`
  carry no TCP fields and `tcp_nodelay: None` keeps the OS default.
- **BREAKING** (#800): one bounded blocking I/O policy. Every syscall arms its
  own timeout, so timeouts are no longer saved and restored; failing to arm
  a timeout is `Io` on every transport; an unrepresentable timeout is
  `InvalidParameter` naming the field (was `InvalidRequest`), checked once in
  `validate()`; an interrupted UDP send is retried within its budget. One
  write loop, one datagram truncation policy and one Sony response parser
  serve all transports.
- **BREAKING** (#795): `system().version()` is gated by the
  `HasVersionInquiry` marker and the `VersionInquiry` typed-support surface;
  the PTZOptics profiles (`PtzOpticsG2`, `PtzOptics30X`, `PtzOpticsG3`) no
  longer expose it. Previously the typed version inquiry compiled for every
  profile. On the PTZOptics G2 bench (PT30X/PT20X/PT12X-NDI G2, ARM firmware
  6.3.51THI, 6.3.76THI and 6.4.18SHI, 2026-10-04) `81 09 00 02 FF` returns
  the two-byte payload `00 52`, which no cited source defines, so the 7-byte
  Sony decoder always failed. G3 is gated under the same source-evidence rule
  but was not bench-tested. `raw::Inquiry` remains available on those
  profiles. Sony, Nearus and `GenericVisca` profiles keep `version()`, each
  citing its model's `CAM_VersionInq` row. Custom compile-time profiles must
  implement `HasVersionInquiry` and list `TypedSupportSurface::VersionInquiry`
  in `TYPED_SUPPORT`; persisted runtime profiles must add `"version-inquiry"`
  to `typed_support` (see `docs/camera_profile_support.md`).
- **BREAKING** (#795): `FocusZone` is `#[non_exhaustive]` and gains
  `FocusZone::Zone03`. Every camera on the G2 bench reports focus zone
  `03` and accepts `81 01 04 AA 03 FF`, a value no vendor source documents;
  2.0.0-rc.2 rejected it, so `focus().zone()` failed on all of them. The
  variant is named by its value because its meaning is unsourced. Setting a
  zone is checked against the profile's zone list before any I/O:
  `PtzOpticsG2` and `PtzOptics30X` allow `Zone03`, `PtzOpticsG3` allows only
  the documented Top/Center/Bottom, and decoding an inquiry reply of `03` is
  accepted everywhere so a read value can always be set back where it is
  supported.
- **BREAKING** (#795, #807, #808): a `ProfileSpec` or `TypedSupportSet`
  persisted by 2.0.0-rc.2 or earlier is refused on load. Every current field
  (`focus_zones`, `optical_zoom_ratio`, `wire_codec`, shutter `exposure`) is
  required and built-in identities must match the current registry exactly,
  so older built-in specs (which lack `VersionInquiry` and these fields) and
  older custom specs fail with an `InvalidRequest` naming the profile and the
  regeneration call (`ProfileSpec::from_compile_time::<P>()` for a built-in,
  `ProfileSpec::builder` for a custom profile). No older shape is backfilled.
- **BREAKING** (#809): an unknown code byte in any inquiry reply is
  `Error::InvalidResponse { expected, actual }`. Enum and on/off (`02`/`03`)
  replies all decode through one table; several decoders returned the caller
  error `InvalidParameter` before. `#[derive(ViscaInquiry)]` `parser = Mode`
  passes the enum's own error through. Numeric values outside a value type
  stay `ParameterOutOfRange`.
- **BREAKING** (#809, #828): `InquiryData::FlipState { state: FlipState }`
  replaces the `horizontal`/`vertical` fields.
  `FlipState::from(ImageFlipMode)` is the one combined-flip mapping; `Flip`
  and `ImageFlipMode` derive `ViscaEnum`.
- **BREAKING** (#809): `AutoWhiteBalanceSensitivity::to_command_byte` is
  removed; use `u8::from(..)` (the enum derives `ViscaEnum`).
- **BREAKING** (#828): padded replies must have zero padding. A `00 00 0p
  0q` or `00 00 00 0p` reply with a nonzero leading nibble is
  `InvalidResponseFormat` instead of having the nibbles dropped.
  `Nibbles::u8_pair`/`last_nibble` are replaced by
  `zero_extended_u8`/`zero_extended_nibble`; derived `parser =
  Nibble`/`LastNibble` inquiries use them.
- **BREAKING** (#828): `InquiryData::SharpnessPosition::position` and
  `InquiryData::Brightness::position` are `u8`; gain, contrast and luminance
  replies keep both `0p 0q` digits (gain previously decoded only the last
  nibble).
- **BREAKING** (#828): a malformed Sony BRC-300 pan/tilt reply is
  `InvalidResponseLength`, as for every profile (was `DecoderNotFound`).
- **BREAKING** (#811): `visca_command!` unit commands derive `Default` and get
  `const fn new()`; a downstream unit command that defines its own
  `new`/`Default` must delete them. `bytes`/`prefix` accept any `[u8; N]`
  expression; bodies never include the address byte.
- **BREAKING** (#810): `Envelope::frame_into` rejects an empty message with
  `InvalidRequest` (it cleared the output and succeeded), and with IP
  addressing every address, `0x88` included, is sent as `0x81`: VISCA over IP
  fixes the camera address at 1.
- `RedTuning`/`BlueTuning` gain `to_protocol_value`; the three centred levels
  expose `WIRE_CENTER` (#809).
- **BREAKING** (#827): in `test-utils`, the testkit's VISCA reply frames are
  built in one module, shared with `ViscaCameraSimulator`, and Command Buffer Full
  has one frame shape, the socketless `90 60 03 FF`. Accordingly
  `testing::testkit::helpers::buffer_full()`,
  `helpers::errors::syntax_error()` and
  `helpers::errors::command_buffer_full()` no longer take a socket argument.
  `helpers::VISCA_TERMINATOR` is removed; use
  `grafton_visca::command::VISCA_TERMINATOR`. `helpers::sony_ack`,
  `sony_complete`, `sony_ack_with_sequence` and `sony_complete_with_sequence`
  are removed: build any Sony-enveloped reply with the new
  `helpers::sony_reply(sequence, &frame)` (for example `sony_reply(seq,
  &helpers::ack(1))`), and read a request's sequence with the new
  `helpers::sony_sequence(&request)`, which returns `None` for raw VISCA and
  panics on a malformed envelope. `helpers::inquiry_reply(&payload)` is new
  and builds `90 50 <payload> FF`.
- **BREAKING** (#826): in `test-utils`, the unused `logic_test!` and
  `timeout_test!` macros are removed from the crate root. Integration tests
  that run one scenario per runtime or facade use the suite's shared
  `runtime_matrix!` / `facade_matrix!` harness instead.
- `ScriptedTransport` and `ScriptedBlockingTransport` run one step queue. A
  scripted receive error is only ever a `Step::InjectError` and reaches `recv`
  unchanged on both facades (previously the async transport could map a queued
  error to a timeout), a `Step::DynamicResponse` runs with the script unlocked
  on both, and lock-poisoning panics name the transport that owns the script.
  `ScriptedBlockingTransport::with_config` is added, matching the async
  transport. (#827)
- **BREAKING** (#818): capability flags that duplicated a fact are gone.
  Removed `Capabilities::{supports_hue, has_gamma, has_luminance,
  has_color_temp, has_rgb_gain, has_noise_reduction, has_iris_control,
  has_digital_zoom, has_focus_zone, has_exposure_comp,
  exposure_comp_profile_range}` and the trait constants
  `ImageProcessing::{SUPPORTS_HUE, SUPPORTS_GAMMA, SUPPORTS_LUMINANCE,
  SUPPORTS_NOISE_REDUCTION}`, `WhiteBalance::{SUPPORTS_COLOR_TEMP,
  SUPPORTS_RGB_GAIN}`, `Focus::SUPPORTS_FOCUS_ZONE` and
  `Exposure::SUPPORTS_EXPOSURE_COMP`. The `Option` or list is the fact:
  `hue_range`, `gamma_range`, `luminance_range`, `color_temp_range`,
  `iris_range`, `zoom_range_digital`, `exposure_comp_range` `.is_some()`;
  both `red_gain_range` and `blue_gain_range`; `!focus_zones.is_empty()`;
  `has_2d_nr || has_3d_nr`. `Exposure::EXPOSURE_COMP_RANGE` is
  `Option<CapabilityRange<i8>>` (default `None`), `Focus::FOCUS_ZONES`
  defaults to empty, and `Presets::PRESET_SPEED_RANGE` /
  `Capabilities::preset_speed_range` are `Option` (`None` where the model
  documents no preset recall speed). One crate-private rule maps each typed
  surface to its metadata; profile validation, typed request validation and
  a both-direction registry test (with an explicit per-row `withheld` list)
  all use it.
- **BREAKING** (#808, #828): positive tilt is up for every profile. Degrees
  are positive right and positive up. `SonyBRC300` and `NearusBRC300` mapped
  positive tilt to down; their tilt scale is now `+208` units per degree (raw
  `493D`, up, is about +90°), so every BRC-300/Nearus tilt angle and
  degree-based limit changes sign. Pan is unchanged (BRC-300 raw pan stays
  reversed, `08A58` is left), and so are raw positions and the other
  profiles, whose scales already mapped positive tilt to up while the docs
  said down. A per-profile test pins the encoded direction of +45° pan and
  tilt. PTZOptics, FR7 and BRC-H900 raw directions follow the R8 convention
  unverified (see Known unverified facts).
- **BREAKING** (#828): `Presets::MAX_PRESETS` is `HIGHEST_PRESET`.
  `Presets::HIGHEST_PRESET` and `Capabilities::highest_preset` replace
  `MAX_PRESETS` and `max_presets`, which were documented as a count but used
  as the highest index: presets are `0..=highest_preset`. A runtime profile
  with presets and `highest_preset: 0` (one preset) now builds. The
  capability summary prints `Presets: 0..=N`.
- **BREAKING** (#818): the 2D noise-reduction mode has its own marker.
  `HasNoiseReduction2DMode` / `TypedSupportSurface::NoiseReduction2DMode`
  (`noise-reduction2-d-mode`) gates `noise_reduction_2d_mode()` and
  `set_noise_reduction_2d_mode` (`04 50`); `HasNoiseReduction2D` and
  `HasNoiseReduction2DControl` now cover the `04 53` level only. The PTZOptics
  profiles carry all three.
- **BREAKING** (#818): motion sync is one fact.
  `MotionSyncMetadata::MOTION_SYNC_SPEED_RANGE: Option<CapabilityRange<u8>>`
  (default `None`) and `Capabilities::motion_sync_speed_range:
  Option<RangeInclusive<u8>>` replace `MotionSyncMetadata::{SUPPORTS_MOTION_SYNC,
  MAX_MOTION_SYNC_SPEED}` and `Capabilities::{has_motion_sync,
  max_motion_sync_speed, max_motion_sync_speed_profile}`. `None` means no
  motion sync; a range must lie in `MotionSyncSpeed`'s `1..=24`, and typed
  motion-sync speeds outside it are `ParameterOutOfRange` with its bounds.
  The registry rows declare `motion_sync: { speed_range: None }`.
- **BREAKING** (#822): default ports and position inquiries have one source.
  `SupportsTcp` / `SupportsUdp` are plain markers (`DEFAULT_TCP_PORT` /
  `DEFAULT_UDP_PORT` removed); `CameraConfig::tcp` / `udp` resolve a
  host-only address through `CompileTimeProfile::TRANSPORTS`, exactly like
  `.transport(TransportOptions::tcp(..))`, and fail to build for a profile
  that implements the marker without declaring the port.
  `Capabilities::{default_tcp_port, default_udp_port}` are removed (use
  `ProfileSpec::transports()`), and `ProfileMetadata::POSITION_INQUIRY_SUPPORT`
  is removed (`CompileTimeProfile::POSITION_INQUIRIES` is the fact motion
  observation reads). `ProfileGroup::{uses_sony_encapsulation, supports_tcp,
  supports_udp, supports_serial, inquiry_support}` are derived from the
  member profiles (every member; weakest inquiry level).
- **BREAKING** (#823): `*Ext` validators validate once and never clamp.
  `CapabilityRange::validate` is the single range check behind every
  `validate_*` helper, and `CapabilityRange::clamp` is removed.
  `PanTiltExt::validate_{pan,tilt}_speed`, `ZoomExt::validate_zoom_speed` and
  `FocusExt::validate_focus_speed` return `Result<u8, ValidationError>` and
  reject out-of-range speeds, as request validation does, instead of
  clamping. `ExposureExt::validate_iris` reports an absent iris as
  `NotSupported("iris")`.
- **BREAKING** (#818, #828): iris and bright positions are table domains, and
  `BrightnessLevel` is the Bright Direct wire byte.
  `capabilities::CapabilityDomain<T>` (bounds plus the positions the source
  table does not list; `new`, `with_gaps`, `min`, `max`, `gaps`, `bounds`,
  `contains`, `validate`; serde `{min, max, gaps}`) is the type of
  `Exposure::IRIS_RANGE`, `Exposure::BRIGHTNESS_RANGE`,
  `Capabilities::iris_range` and `Capabilities::exposure_brightness_range`.
  One admission rule serves the `*Ext` helpers and request validation: a
  gap is `Error::InvalidParameter`, a value past the bounds
  `ParameterOutOfRange`. `types::BrightnessLevel` wraps a plain `u8` wire
  byte instead of a `u16` range: `new` is infallible, `TryFrom<u16>` refuses a
  value above `0xFF`, and its percentage and `Raw` conversions are removed.
  `ExposureExt::validate_brightness` takes `u8`. Each profile's bright domain
  is the sole admission check.
- **BREAKING** (#828): tuning may only make retries more conservative.
  `ProfileSpec::validate_tuning` rejects an `OperationalTuning::retry_timing`
  first backoff below 50 ms, a ceiling below the larger of 500 ms and the
  profile busy timeout, or a budget below the larger of ten seconds and the
  busy timeout; a request whose own budget (twice its governing deadline) is
  longer than the override keeps its own. `retry_limit` may only lower the
  default base retry count of 3 (previously up to 32).
- **BREAKING** (#716, #828): built-in profile facts follow their cited
  sources.
  - PTZOptics G2/G3/30X: the focus range is the full `0x0000..=0xFFFF` wire
    domain (the `0x1000..=0xF000` limits were Axis-only). None claims socket
    cancel: on the PTZOptics G2 bench (PT30X-NDI G2 and PT12X-NDI G2,
    2026-10-05) `81 2y FF` is answered with a syntax error and the move
    completes; G3 is unsourced and untested.
  - EVI-H100 (R8): serial only (RS-232C/RS-422); pan `-0x1E1B..=0x1E1B`
    (±170°) and tilt `-0x038B..=0x0FF0` (−20°…+90°) at 7707 units per 170°;
    pan/tilt speed maxima `0x18`/`0x17`; gain `0x00..=0x0F`; presets 0–5
    with no preset recall speed; the 240 ms post-preset `Command not
    executable` window as its busy timeout (FR7 no longer carries it); its
    own shutter table `00` (1/1 s) through `15` (1/10000 s); iris `00` and
    `05..=11`, bright `00` and `05..=1F`. Gains `HasRgbGain`,
    `HasExposureCompensation`, `HasBrightnessControl`, `HasOnePushFocus`,
    `HasDigitalZoomToggle` and `HasDigitalZoomRange` (digital positions up to
    `0x7AC0`); drops color temperature, RGB tuning, image flip and mirror.
    WDR is metadata only (R8's `04 3D` is not the typed `04 25` command).
  - BRC-300 (R12) and Nearus BRC-300 (R21): serial only; their own shutter
    table `02` (1/4 s) through `15`; gain `0x00..=0x07`, iris `0x00..=0x11`,
    bright `0x00..=0x17`; gain `HasOnePushWhiteBalance`, `HasImageFlip`,
    `HasRgbGain`, `HasExposureCompensation` and `HasBrightnessControl`; drop
    the focus near-limit inquiry. Nearus uses the BRC-300 one-speed,
    five-nibble pan/tilt frame, signed limits and `01..=18h` speeds that R21
    documents, gains `HasSonyAutoSlowShutter`, drops saturation control,
    and has presets 0–5 at speed 1–24.
  - BRC-300 (R12) and Nearus BRC-300 (R21) zoom: optical `0000`..`4000` (x12;
    was `0x1068`) and optical-plus-digital `4000`..`7F00` (x4) through
    `04 47`; both gain `HasDigitalZoomToggle`, `HasDigitalZoomRange` (`CAM_DZoom`
    `04 06`) and `HasOnePushFocus` (`04 18 01`). Normalized optical zoom `1.0`
    now sends `0x4000`.
  - EVI-H100 (R8) gains `HasNoiseReduction2D` and `HasNoiseReduction2DControl`
    (`CAM_NR` `04 53 0p`, 0..5, and `09 04 53`), `HasSaturationControl`
    (`CAM_ColorGain` `04 49`) and `HasHueControl` (`CAM_ColorHue` `04 4F`),
    each byte for byte. R8's aperture and picture effect are reported as
    metadata, but their typed surfaces are withheld: the sharpness surface also
    sends the `04 05` mode R8 lacks, and R8's picture-effect inquiry reports
    Neg.Art as `02`, which the typed inquiry decodes as Off.
  - Generic VISCA: only what R8, R12 and R21 all document — shutter codes
    `02` through `15`, iris `00` and `05..=11`, presets 0–5 with no preset
    recall speed, and the One Push AF trigger (`HasOnePushFocus`); drops the
    focus near-limit inquiry.
  - Sony FR7 and BRC-H900 advertise no shutter codes: FR7 had been given the
    PTZOptics table and the others a shared table that sent `05` (1/30 s) for
    1/1000 s. **Known unverified:** the shutter tables of the FR7 (R7) and
    BRC-H900 (R11) command lists could not be read, so their typed shutter
    positions are refused until a sourced table is recorded; this is a gap in
    the evidence, not a claim that the cameras lack shutter control. Use a
    `raw::Plain` request meanwhile.
  - **Known unverified:** the PTZOptics G2-family shutter table is retained
    as shipped; its sources document only `pq = Shutter Position`. It is
    pending a set/inquire round trip on the PTZOptics G2 bench.
- **BREAKING** (#828): the color-temperature inquiry has its own marker.
  `camera.white_balance().color_temperature()` and `ColorTemperatureInquiry`
  require `HasColorTemperatureInquiry` / `TypedSupportSurface::ColorTemperatureInquiry`
  (wire tag `color-temperature-inquiry`), because only the PTZOptics G2
  one-byte `90 50 pq FF` reply is sourced. `PtzOpticsG2` and `PtzOptics30X`
  carry it; `PtzOpticsG3` and `SonyBRCH900` keep `HasColorTemperature` (mode
  and setters) but the inquiry no longer compiles for them, and the dyn and
  runtime paths return `FeatureNotSupported` before any I/O.
- **BREAKING** (#828): an inconsistent pan/tilt framing cannot be built.
  Sony BRC-300 framing with unsigned-centered coordinates is rejected where a
  profile is made: `ProfileSpecBuilder::build`, `ProfileSpec` and
  `PanTiltCoordinateConversion` deserialization return `InvalidRequest`
  naming `pan_tilt_coordinates`, and a compile-time profile declaring it
  fails to build at `PanTiltCoordinateConversion::for_profile`. Encoding a
  position or limit command, decoding the position reply and
  `Response::parse_with_profile` no longer check it. The builder's
  separate overlapping-speed rule now names only
  `capabilities.pan_speed`/`tilt_speed`.
- A runtime profile granting `PtzOpticsPresetRecallSpeed` without a
  `preset_speed_range` is rejected by `ProfileSpecBuilder::build`; the
  surface's metadata rule requires the range, so it no longer fails on every
  request instead.
- (#821) `ProfileSpec` stores one `ProfileFacts` value; the compile-time
  identity check is its derived equality and the serde shape is unchanged.
  The five command timeout categories are reached through one accessor.
  `CommandTimeouts::DEFAULT` names the standard table.
- The `cancellation` example drives an EVI-H100 over RS-232C (both its
  transport and socket cancel are documented) and needs
  `transport-serial-tokio`.
- Stable hardware policy (supersedes #753's five-row requirement): a stable
  2.0+ release requires `Pass` on HW-01, HW-04 and HW-05; HW-02 (Raw serial)
  and HW-03 (Sony UDP) may instead be `Not verified — accepted known
  limitation (<reason>)` with a dated maintainer decision, and the release
  validator enforces that. The 2026-10-07 bench evidence is published under
  `.github/hardware-evidence/` (#795).

### Removed

- **BREAKING** (#777): `Cancellation`, `blocking::Cancellation`, and
  `dynapi::DynCancellation`. `cancel` returns the `CancellationOutcome`
  itself.
- **BREAKING** (#777): `CancelRejected`. A refused cancellation is the
  plain `Error`, and the handle is unaffected.
- **BREAKING** (#780): `Error::TransportBusy`. Blocking submission queues
  work that cannot be written yet, as async submission always has.
- **BREAKING** (#780): The `'session` lifetime on the blocking `Camera`,
  `Operation`, and `BlockingDynSessionCamera`; noun accessors keep only
  their `'view` borrow of the camera.
- **BREAKING** (#780): `blocking::Session::drain_diagnostics`. Use
  `subscribe_diagnostics`.
- **BREAKING** (#813, #815, #828): `pan_tilt().up/down/left/right` on the
  blocking, async and `Dyn*` surfaces. Use
  `move_direction(PanTiltDirection::…, pan, tilt)`, which sends the same
  frame.
- **BREAKING** (#813): `DYN_NOUN_TARGET_METHOD_COUNT`,
  `DYN_NOUN_INQUIRY_METHOD_COUNT`, `DYN_NOUN_COUNT`,
  `DYN_NOUN_CONVENIENCE_METHOD_COUNT` and `DYN_NOUN_CONVENIENCE_METHODS`, which
  were exported from the crate root, `dynapi`, `prelude::r#async` and
  `prelude::dyn_api`.
- **BREAKING** (#813): `types::Coarse` and
  `{Pan,Tilt,Zoom,Focus}Speed::from_coarse`; use `SpeedLevel` with `From`.
- **BREAKING** (#813): `EncodeError`; `Request::write_into` returns
  `Result<usize>`, and `#[derive(ViscaInquiry)]` expands to the same
  signature.
- **BREAKING** (#806): `command::{FocusSpeed, Version, TallyStatus,
  NightDayMode, IrisControl}`, `SetMotionSyncPreset::from_preset`,
  `MotionSyncSpeed::from_preset` and the `motion_sync().set_preset(u8)`
  accessor.
- **BREAKING** (#807): `TryFrom<Fraction> for ShutterSpeed` (its table matched
  no profile).
- **BREAKING** (#808): the profile-less G2-geometry helpers
  (`PanTiltPosition::as_degrees`, `PanTiltPositionDeg::to_raw`),
  `PanTiltPositionRaw`, `types::{PanPosition, TiltPosition}`, the
  `PanTilt::*Raw` variants, `ZoomPositionExt` (now inherent),
  `ZoomPosition::normalized_against`, `units::Magnification`, and the
  magnification methods on `Capabilities` and `ZoomExt`.
- **BREAKING** (#819): `camera::profiles::{G2Gain, G2PresetId}` (`G2Gain`
  offered 24 dB, which the G2 profile rejects),
  `ExposureExt::find_shutter_speed` and the orphan `exposure_constants.rs`.
- **BREAKING** (#828): `ExposureExt::fstop_to_iris_units`, an uncalibrated
  placeholder that returned the minimum iris for a NaN f-stop.
- **BREAKING** (#798, #799): `TransportBuilderExt`,
  `BufferConfig::for_sony_ip`, `NetTransportBuilder::{udp_buffers,
  raw_ip_buffers, sony_ip_buffers}`, `declare_net_transport!`,
  `new_default`, the blocking `Tcp::connect` / `connect_timeout` and
  `Udp::connect`, and `serial::Config::camera_address`.
- **BREAKING** (#819): `Error::InvalidPreset`, whose only producer was the
  removed `G2PresetId::new`. An out-of-profile preset number is
  `Error::ParameterOutOfRange`.
- **BREAKING** (#828): `Error::DecoderNotFound`, which a Sony BRC-300
  pan/tilt reply of the wrong length returned. That reply is now
  `InvalidResponseLength` (see the Sony BRC-300 pan/tilt reply entry under
  Changed).
- (#796) The executable 1.x behavioural-parity corpus
  (`.github/behavioral-parity-1x/`), its validator and CI job, and
  `docs/behavioral_parity_1x.md`. `docs/migration_2_0.md` is the single
  record of differences from 1.x.

### Fixed

- Fixed a second admission or cancellation overwriting the one the async owner
  retains while a raw correlation release is due (#775). While that single
  deferred slot is occupied, the actor no longer selects further admissions
  or cancellations. They wait, in order, in their existing bounded channels.
  Receive, the release timer, shutdown, and control are still driven, so the
  release can resolve. Previously, two ready boundaries at the release
  instant hit a debug assertion in debug builds. In optimized builds the
  first boundary was replaced, its caller saw a spurious owner-disconnected
  error, and a deferred cancellation never reached the engine.
- Fixed a boundary retained behind a raw release being lost, rather than
  answered with the terminal error, when the async owner task unwinds (D25,
  #776).
- `ViscaInquiry` accepts binary and octal `opcode`/`subcode` literals; it
  previously rejected them as not fitting in a `u8` (#824).
- **BREAKING** (#807): `ColorTemp::try_from(Kelvin)` uses the single
  `ColorTemp::from_kelvin` mapping (2500–8000 K, nearest 100 K step), so
  3200 K encodes `0x07` instead of `0x0B`.
- **BREAKING** (#828): the speed/level `From<Raw<_>>` conversions, which
  silently clamped invalid values to the minimum, are now `TryFrom<Raw<_>>`
  returning the type's range error.
- (#819) Shutter code `0x00` (the generic 1/30 s step) is constructible,
  encodes as `81 01 04 4A 00 00 00 00 FF` and decodes on every generic-table
  profile.
- (#808) `PanTiltCoordinateConversion` deserialization rejects zero or
  non-finite scales, and `PtzOptics30X` at 30x now reaches the optical
  maximum `0x4000` (its previous scale made 30x unreachable).
- (#814) `ColorTemperature` declares `MAX_SIZE` 7, its longest frame, instead
  of 8.
- **BREAKING** (#828): `CameraConfig` serial opens no longer broadcast I/F
  Clear by default. Startup writes are selected with
  `CameraConfig::serial_startup(Startup)` / `serial::Config::startup`, and
  every entry point documents what it writes on open.
- (#828) `BufferConfig::recv_buffer_size` is the largest accepted frame and
  the per-read size, and `max_buffer_size` bounds input carried between
  reads with room for one more read, so a burst of valid replies can no
  longer poison a healthy stream session.
- **BREAKING** (#795): a raw VISCA inquiry over TCP can no longer return
  another inquiry's stale reply as its own value. On the 2026-10-04 bench
  (PTZOptics G2, `5a3e81d1`), a silently stalled TCP stream made a timed-out
  `power().state()` inquiry be re-written six times; when the stall cleared
  the camera answered every copy, and the next `white_balance().mode()` calls
  returned `Ok(Outdoor)` while the camera was in Auto. On a raw stream session
  a reply-timed-out inquiry is now written once and never resent, its reply is
  owed: the next unkeyed inquiry reply from that camera is discarded, and if it
  has not arrived within the profile's `ambiguity_timeout`, only that camera's
  inquiry lane latches — its inquiries and `CompletionOnly` commands fail
  promptly, unwritten, until the owed reply arrives or the session is
  reopened. The session, other cameras, and STOP/ACK-bearing commands keep
  running, with the filtering documented in
  `docs/observability_and_recovery.md`. This is a narrow, documented exception
  to the per-request #671 timeout rule; Raw UDP and Sony-encapsulated sessions
  are unchanged.
- `ViscaCameraSimulator` honours `SimulatorBuilder::with_socket_count`; it
  previously always modelled two sockets. Its busy reply is the socketless
  Buffer Full frame. (#827)
- Raw-VISCA streams: a dispute over a frame two requests could have sent is
  now decided wherever the engine has proof. A request whose staged write
  never left proves the other explanation; for a demoted dispute it only ends
  tracking. A completion learned later proves the `CompletionOnly` command
  accepted. The disputed error then reaches the request that sent it instead
  of ending it Unconfirmed or latching `CommandCorrelationLost`. An ACK bound
  to neither candidate now holds the socket it names and displaces a stale
  owner there (#721), so a late completion or error can no longer reach the
  wrong command (#795).

### Added

- `Capabilities::shutter_speed_for(Fraction)` and `Fraction`
  `Display`/`FromStr`/serde (#807);
  `PanTiltCoordinateConversion::{for_profile, pan_units, tilt_units,
  pan_degrees, tilt_degrees, pan_degree_range, tilt_degree_range,
  to_degrees, to_units}`, `ZoomScale`, `Capabilities::{zoom_scale,
  zoom_scale_for_lens}` (#808).
- `Error::CommandCorrelationLost { camera }` and
  `Error::CommandFailedAfterAck { source }` with their constructors (#795).
- `transport::AddressedBus` and `HasTransportConfig::addressed_bus()` (#828).
  When serial Address Set ran, every `Session::open` (blocking and async,
  including caller-built transports) rejects a registered camera the chain
  did not address with `ConnectionFailed { addr: <port> }`, whose `NotFound`
  source names the camera. Wrapper transports must forward
  `addressed_bus()`.
- `Focus::FOCUS_ZONES`, `Capabilities::focus_zones` and
  `Capabilities::supports_focus_zone()` (#795) expose each profile's settable
  focus zones; the list is empty exactly when focus-zone control is
  unsupported.
- `Error::InquiryCorrelationLost { camera }` (#795) reports a latched raw-TCP
  inquiry lane (`ErrorKind::NotExecutable`, not retryable, failure context
  `Terminal`/`NotAccepted`). The session stays live; reopening it recovers the
  camera's inquiries.

### Internal

- The async owner's source arbitration (source phase, fairness ceiling,
  control allowance, raw-release proof and retained-boundary slot) lives in
  one executor-free coordinator, which the blocking worker also runs, and
  both owners resolve retained raw stream input with one shared routine
  (D25, #776).
- (#801, #802) Blocking and async owner handles, receipt waits, halt,
  cancellation and control requests are expanded from one source;
  settlement polling (`wait_until_idle` and targeted settlement) is one
  sans-I/O `SettlementPoll` driven by each owner, and five-axis position
  sampling is assembled once. The movement detector exists only with a
  baseline, removing its invariant errors.
- (#804) The two owner transport adapters are one `TransportAdapter` with a
  per-facade driver containing only the native send and read.
- (#805) The four public camera views share one generated getter set; the
  Tokio and smol `Executor` impls come from one macro; a parity test asserts
  `Session`, `CameraSession`, `Camera` and `Operation` expose the same method
  set on both facades.
- (#817) The dynamic custom-request erasure layer is one generic
  `ErasedOperation<K>` adapter and submit path; `raw::Targeted` and
  `raw::AppliedOnly` are generated from one definition, and the raw policy
  accessors and `Request` forwarding are written once.
- (#803) One `Lane` enum is shared by the engine, the stream ledger and the
  owner; a ready request's owner wake and its dispatch use the one per-lane
  dispatch gate, and the inquiry cooldown is encoded once, as pacing.
- One frame writer, one step encoder, one nibble encoder and one address-free
  byte catalogue whose shared command/inquiry registers are declared once; raw
  admission and serial startup recognise Address Set / I/F Clear from it
  (#810, #811).
- The built-in inquiry table has one row grammar and one generator; response
  lifting has one body (#812).
- (#813, #814, #815) One source per built-in command fact: the ledger list
  defines `BuiltinCommand`, `ALL` and the classification; each request is one
  `builtin_request!` entry naming its ledger row, with its encoded size
  measured from the encoder; one noun-table row grammar generates the
  blocking, async and `Dyn*` facades, re-exports, typed-request inventory and
  the typed inquiries' runtime gates. Unknown macro flags are compile errors.
- The test-only auto-detect framing mode and its constructors are removed.
- (#827) `DeterministicExecutor::block_on_bg` and `run_until` share one driver
  loop with its tunables defined once;
  `ExecutorExt::spawn_detached_ignore_result_with_logging` has one
  implementation for every executor.
- (#825) Integration tests share one fake camera
  (`tests/common/fake_camera.rs`): the reply frames (the testkit's own frame
  module, compiled through `#[path]`), a scripted `FakeCamera` with blocking
  and async wires, and bounded wait helpers with one budget. Blocking fakes
  share one documented idle-read model. About 55 hand-written fake transports,
  the copied Sony envelope builders, wait helpers, `one_frame` and reply
  constants are gone; each remaining local fake states why.
- (#826) Async/blocking twin test files are merged into single scenarios run
  on both facades and on Tokio and smol (`tests/common/matrix.rs`); the
  runtime matrix is defined once; tests that awaited several scenarios in one
  case are split into one case per scenario per runtime; the smol dyn-api and
  async-facade smoke files are folded into their Tokio counterparts over one
  fixture.
- Exposure-compensation and combined image-flip validation read
  `ExposureCompensationLevel::value` and `From<ImageFlipMode> for FlipState`
  instead of restating the centred offset and the flip mapping.
- The compile-fail harness accepts `//@ build` for fixtures whose contract is
  a post-monomorphization error; the pan/tilt framing assert and the
  `SupportsTcp`/`SupportsUdp` port asserts are pinned that way.
- Registry tests no longer restate marker-versus-metadata agreement for
  brightness, contrast, sharpness, iris and picture effect; the two-way
  surface metadata test is the single check.

## [2.0.0-rc.2] - 2026-09-04

The 2.0.0-rc.2 release candidate corrects two public integration defects found
while porting a downstream application to the owner-backed 2.0 API.

No physical hardware validation has been performed, and no hardware support has been verified for this release candidate.

### Changed

- **BREAKING** (#773): Superseded the Sony BRC-300 portion of #716's broad
  image-subcontrol verdict after a direct R12 audit established the standard
  `CAM_BackLight` control and inquiry rows. `SonyBRC300` now reaches that typed
  surface through the canonical `camera.image()` noun while every other image
  row remains independently capability-gated. Runtime `ProfileSpec` values
  must likewise grant the base image noun before granting typed backlight
  support; previously accepted contradictory custom profiles are rejected.
- **BREAKING** (#772): Runtime TCP, UDP, and Tokio serial connectors now
  explicitly return `Send` futures. Standard Tokio `Connect` constructors can
  therefore be boxed or spawned before polling; custom `Runtime`
  implementations must return `Send` connector futures as well.
- Expanded the 2.0 migration guide with a downstream adapter recipe validated
  during a downstream port, covering exact async `Connect` renames, owner-backed
  `Camera<P>` storage, root-control-to-noun and idle-wait mappings, consuming
  type-erased operation handles, single-boundary future erasure for layered
  async traits, resilient application error conversion, and the
  2.0.0-rc.1 generic connector-future `Send` defect fixed in rc.2.

## [2.0.0-rc.1] - 2026-09-04

The 2.0.0-rc.1 release candidate. 2.0 is a clean break from the 1.x API;
`docs/migration_2_0.md` maps every pre-2.0 vocabulary item to its
destination.

No physical hardware validation has been performed, and no hardware support has been verified for this release candidate.

The last published release is **1.1.0**. The `[1.2.0]` section below records
the still-unpublished 1.x release branch; it is not a Git tag or a crates.io
release.

`settled` in this release candidate is a profile-selected protocol settlement
condition — a profile-declared completion-is-settled signal or two
affected-axis position samples within tolerance. It is an intended indication
of target rest, not a bench-verified assertion that physical motion ended;
exact model/firmware/transport/command evidence remains pending in the
[hardware release checklist](docs/hardware_release_checklist.md). Historical
entries below retain their original wording.

### Added

- **Corrected the public failure model for transient transport work** (#755).
  `Error::TransportError` now has its own retryable `ErrorKind::Transport` and
  a 50 ms suggested retry delay, matching its live-session contract. Blocking
  TCP and UDP use best-effort RAII timeout restoration, so a cleanup failure
  cannot replace a completed write or copied read result. Blocking metrics now
  read a shared owner-turn snapshot while a request is in flight, rather than
  competing for the transport turn; the async receive-fairness comment now
  describes the buffered-receive rule the actor implements.

- **Published and continuously exercised the remaining documentation/example
  contract** (#730). The private engine transition table, Sony sequence-width
  decision, raw-correlation rules, and owner invariants now render on docs.rs
  through the public `architecture` documentation module. Public
  `InquiryKind`/`InquiryData` variants carry generated rustdoc instead of a
  blanket `allow(missing_docs)`. A hardware-free blocking cancellation example
  proves the supported socket-cancel outcome, the Tokio example now defaults to
  cancel-capable G3 hardware while retaining an explicit G2 rejection mode, and
  recovery now re-queries before deliberately restoring desired state. CI runs
  all six hardware-free examples, checks the truly empty feature surface, and
  compiles the Tokio/dynamic/serial example union at Rust 1.88. The usage,
  migration, memory-bound, and example guides now match the actual feature,
  constructor, buffer, timeout, address, and failure behavior; repeated raw
  recovery rules link to canonical architecture anchors.

- **Added bounded Sony transport-control handling and protocol fuzz coverage**
  (#727). `SessionConfig` and `CameraConfig` now expose the disabled-by-default
  `with_sony_sequence_reset_on_connect` opt-in; compatible Sony-encapsulated
  sessions send the exact `02 00` / `01` RESET packet before the owner accepts
  work and reset their local sequence allocator to zero. One- and two-byte
  `02 01` control replies are retained as
  `DiagnosticResponse::SonyControl { code }` without being mistaken for VISCA
  correlation evidence. The cargo-fuzz package now drives the raw response
  parser and complete generated inquiry-decoder inventory, raw/Sony stream
  framer, Sony envelope, and strict response-target router from committed
  corpora. That expanded matrix found and now pins an out-of-range centered
  exposure/red/blue decoder input that previously panicked in debug builds.

- `dyn-api` no longer implies `async`: blocking sessions now expose
  `camera_dyn()` / `camera_dyn_for(target)` and the native
  `BlockingDynSessionCamera`, so a custom runtime `ProfileSpec` can execute
  commands, inquiries, and operations without a compile-time profile marker,
  futures, or an executor (#720). The async session has matching selectors for
  `DynSessionCamera`. `ProfileSpecBuilder` and `ProfileTimingBuilder` failures
  now name the exact field or coupled fields behind every rejected invariant;
  the custom-request example drives its runtime-built profile end to end.

- **Added a raw reply-shape axis (`raw::RawReplyShape`)** (#700) so a raw caller
  can declare what the camera will send back, instead of every raw command being
  assumed to follow the ACK-then-completion protocol. The axis is carried on
  `raw::Policy`/`raw::Spec` (set with `Policy::with_reply_shape`, read with
  `reply_shape()`) and lowered through preparation into the engine as a
  protocol-policy fact — the engine never infers it from the wire bytes:
  - `AckThenCompletion` is the default, so existing raw code and every built-in
    command are unchanged.
  - `CompletionOnly` expresses a vendor frame that completes with no
    acknowledgement: it earns no socket, skips the unacknowledged-ACK gate (so a
    missing ACK can neither fail nor poison it, fixing the pre-#671 poison and the
    post-#671 single-request `UnsequencedCommandUnconfirmed` failure for such
    frames), terminates on the completion frame or a bounded completion deadline,
    and holds the target's command channel exclusively so its completion cannot
    misbind to another command.
  - `NoReply` expresses a fire-and-forget frame that terminates on a successful
    transport write; a later reply the camera nonetheless sends is ignored.
  - A `reply_shape()` accessor is added to `raw::Plain`, `raw::Targeted`,
    `raw::AppliedOnly`, and the `Request` trait (defaulting to
    `AckThenCompletion`). `raw::Inquiry` rejects any non-default shape at
    construction, since an inquiry always awaits its reply. A new
    `observability::DiagnosticPhase::AwaitingCompletion` reports the new phase.
    This is a follow-up to #678/#679 (PR #699); owner-only wire primitives (socket
    cancel / interface clear) remain rejected at construction regardless of reply
    shape. Public API snapshots regenerated.

- **Published the remaining 2.0 documentation and example deliverables** (#686),
  the spec's §1193–1204 release items that were still missing. Docs-only; no
  public API or snapshot change.
  - The crate docs gain a `## Terminology` section defining the 2.0 lifecycle
    vocabulary — session, target, prepared, admitted, applied, targeted,
    applied-only, settled, the three deadline classes, cancel intent, cancelled,
    completed, cancellation unconfirmed, detach, close, and poison — written to
    the settled post-#671 behavior (the per-request `UnsequencedCommandUnconfirmed`
    is distinguished from the pre-ACK cancellation-ambiguity `CancellationUnconfirmed`,
    and whole-session poison is the strict opt-in / genuine correlation loss).
  - `docs/architecture_2_0.md` now publishes the engine phase/cancellation
    transition table (documenting the `pub(crate)` `Phase` and `CancelState`
    variants that never reach rustdoc) and the §10 operational-invariants list,
    both derived from `src/runtime/engine`.
  - Six runnable example programs are added and listed in `docs/examples.md`:
    `cancellation` (the supported `Cancellation`/`outcome` path and the
    PTZOptics G2 unsupported-post-send `NotSupported`/`CancelRejected` recovery),
    `motion_safety` (`is_moving`/`is_moving_axes`/`wait_until_idle`/`stop_all_motion`),
    `custom_request` (a custom `PlainCommand` and `OperationCommand` plus a runtime
    `ProfileSpec`), `dyn_quickstart` (a `DynTargetedOperation` and a
    `DynAppliedOperation`, using the explicit `settled_with_timeout` /
    `applied_with_timeout` forms), `multi_camera` (`camera_for` over two serial
    targets), and `recovery` (fresh-session rebuild after `requires_new_session()`
    with a re-callable transport factory and end-to-end re-query).
  - `docs/migration_2_0.md` corrects the wrong 1.x-side names (`wait_until_idle`
    and `AffectedAxes` never existed in 1.x — the real names are the `await_*_idle`
    family and `Axes`) and maps the previously unmapped 1.x clusters:
    `CameraBuilder`, `AwaitConfig`, the async cancellation surface
    (`send_command_with_id`, `cancel(CommandId)`, `cancel_command(ViscaSocket)`,
    `cancel_socket`), `await_applied`/`await_settled`, `toggle_menu`,
    `set_normalized`/`set_normalized_in_domain`, the `inquiry_conversions` exports,
    `Capabilities`, `Runtime::connect_tcp`/`TransportHandle`, and the
    feature-resolution inversion (1.x's blocking-XOR-async `mode-async` versus
    2.0's co-enableable `default = ["blocking"]`).

- **Documented idle TCP disconnects and connection liveness** (#544). A new
  "Idle disconnects and connection liveness" section in
  `docs/observability_and_recovery.md` explains why an idle TCP control session
  can be closed by a camera even though the network is healthy: OS-level TCP
  keepalive (enabled by default, idle 10 s / interval 10 s) detects dead peers
  and preserves network-path state but is not VISCA traffic, so a firmware
  application idle timeout can still close a silent session. It gives the two
  application-side levers — a periodic inquiry as a heartbeat to prevent the
  close, and a `requires_new_session()` supervisor rebuild to recover from it
  (with the #680 retained terminal cause keeping later calls informative). The
  `recovery` example header now frames the same idle-drop supervisor scenario,
  and the targeted stable hardware checklist's `HW-04` recovery scenario records
  that hardware evidence (idle interval, heartbeat efficacy, FIN/RST direction).
  Docs-only; no public API or snapshot change.

- **Added `CommandTimeouts`** (audit #685), the public five-field value
  (`quick`, `movement`, `preset`, `long_running`, `network`) for a profile's
  exact command-category completion deadlines. It is the public replacement for
  the withdrawn `timeout` module's configuration types (see Removed); its
  default table preserves the 1.x values (Quick 5 s, Movement 30 s, Preset 60 s,
  LongRunning 300 s, Network 5 s), each built-in profile records its exact
  values, and they are surfaced through `ProfileMetadata::COMMAND_TIMEOUTS`.
- **Added `ProfileTimingBuilder` and `ProfileTiming::builder()`** (audit #685),
  a validated builder for the cohesive `ProfileTiming` value that
  `ProfileSpecBuilder::timing(ProfileTiming)` now takes, so a profile cannot
  accidentally mix fields from two timing policies. Every timing fact is
  required and there are no silent protocol defaults.
- **Added `AffectedAxes::axis_count`** (audit #685), the renamed `len` (see
  Removed): a count of the axes a value carries, always `>= 1` because
  `AffectedAxes` is non-empty by construction (#633).
- **Added `DEFAULT_ADMISSION_CAPACITY` and the `CameraConfig` tuning/admission
  builders** (#631, #561), mirroring the documented session-level surface on the
  standard-transport config: `CameraConfig::{with_tuning, tuning,
  with_admission_capacity, admission_capacity}` and the
  `DEFAULT_ADMISSION_CAPACITY` constant behind the bounded-admission default.
- **Recorded the 2.0 raw-lifecycle `Error` variants** (audit #685).
  `Error::CancellationUnconfirmed` (a recorded cancellation the engine could not
  prove either completed or protocol-cancelled before its correlation quarantine
  expired) and `Error::RuntimeIdentityExhausted` (a private runtime identity
  space exhausted without a safe non-aliasing value) are part of the 2.0 error
  taxonomy — both classify `ErrorKind::Other` and report
  `requires_new_session() == false`. They are new relative to 1.x; the audit
  found them present in the public surface but unlisted, and records them here
  for completeness.
- **Added the `behavioral-parity-1x` CI gate and its 1.x behavioral oracle**
  (#676). A required CI job runs `tests/fixtures/1x_oracle/validate.py` against
  the pinned 1.x oracle commit, proving each mapped v2 test still exists and
  executes and that every approved parity waiver is named in this changelog. See
  the waiver-ratification entry under Changed and `docs/behavioral_parity_1x.md`.
- **Added `OperationalTuning::strict_unconfirmed_poison`** (#671), an opt-in
  (default off) that restores the pre-fix whole-session poison for an
  unconfirmable raw command. The default per-request behavior (see the Changed
  entry below) serves the common live-control case; a deployment that would
  rather hard-fail an entire session than risk a subtle correlation error can set
  this flag, and the session then poisons and reports `StreamPoisoned`. Like the
  wire envelope, it is applied when the session is built and is not changed by a
  later `set_tuning`. This adds one public builder method; the
  `api/2.0.0-rc.1/*.txt` snapshots are regenerated accordingly.

- **Added the serial single-camera constructors** (#650), so serial reaches a
  compile-time-bound camera the same way TCP and UDP do. #568 gave the network
  transports `Connect::open_tcp_camera` / `open_udp_camera` and
  `CameraConfig::open_camera` / `open_camera_async`, but left serial with only
  the owner-backed `open_serial`, so a one-camera serial program still had to
  name its profile a second time through `session.camera::<P>()?` — the
  runtime-checked naming #568 exists to remove. `Connect::open_serial_camera`
  (blocking under `transport-serial`, Tokio async under
  `transport-serial-tokio`) and the configured
  `CameraConfig::<P>::open_serial_camera` / `open_serial_camera_async` now
  return a `CameraSession<P>`. This restores 1.x's shape, where serial was a
  first-class single-camera path on both facades
  (`Connect::open_serial_blocking` / `open_serial_async` and
  `CameraConfig::open_serial_blocking` / `open_serial_async`). The async bound
  is unchanged and deliberately unwidened: async serial remains Tokio-only,
  carrying the same `RuntimeSerial<SerialTransport = ...>` bound as
  `Connect::open_serial`. `examples/serial_async_demo.rs` opens through the new
  constructor, which returns it to the shape its 1.x counterpart had.

- **Added runtime timeout and tuning reconfiguration** (#631), restoring the
  capability 1.2.0 shipped as `Camera::set_timeout_config` (#575). `set_tuning`
  and `tuning` are on the blocking and async `Session` and `CameraSession`, so
  an application that has to widen `ack_timeout` on a congested venue network no
  longer has to `close()` and reopen, dropping every in-flight command to do it.
  The update travels through the owner's control boundary — a control message to
  the async actor, the caller's own owner turn in the blocking mode — so the
  owner is its only writer and two handles reconfiguring at once resolve
  last-writer-wins with no torn value in between. The scope is stated plainly
  because it is narrower than 1.2.0's: **every request prepared after the update
  uses the new values**, and the owner's session-wide pacing and per-target
  socket capacity are re-derived immediately, but **a request already in flight
  keeps the deadlines it was admitted with**. 2.0 stamps a request's deadlines
  once, at preparation, where 1.2.0 recomputed them on every housekeeping pass;
  nothing is re-timed underneath a receipt a caller is already holding. Cancel
  and resubmit to move a running command onto a new deadline. The update is a
  whole replacement rather than a merge, and it is validated on exactly the
  grounds `SessionConfig::with_tuning` validates on, so a value construction
  would have rejected is rejected here too and leaves the live tuning untouched.

- **Added a typed submission-QoS API without exposing the owner's urgent safety
  lane** (#630), restoring in 2.0 shape the capability 1.2.0 shipped as
  `runtime::Priority` with `set_command_priority` / `command_priority` /
  `execute_with_priority`. The engine always had the four lanes and dispatched
  the highest occupied class first, but the only public route into that choice
  was `raw::Policy` on hand-assembled bytes, so a typed command could not be
  raised for one submission and a chatty handle could not be demoted out of an
  operator's way. `SubmissionClass` is the selector for the lower three lanes;
  it deliberately has no `Urgent` variant. Every camera handle gained
  `set_submission_class` / `submission_class` for a per-handle default and
  `execute_with_submission_class` / `inquire_with_submission_class` /
  `submit_with_submission_class` for a single submission, on the async
  `Camera` and `CameraSession`, the blocking `Camera` and `CameraSession`, and
  `DynSessionCamera` (whose operation twins are
  `submit_targeted_with_submission_class` and
  `submit_applied_with_submission_class`). Both override forms preserve a
  request the crate classifies `ControlClass::Urgent` — the typed stops and
  owner-issued protocol cancellation — so neither accidental handle configuration nor an explicit
  per-call override can weaken STOP safety. `SubmissionClass` has no `Urgent`
  variant, so a QoS override cannot manufacture the safety lane either (the raw
  policy path into the urgent lane is closed separately; see the #678/#679
  Changed entry). Unlike 1.x's priority, QoS also covers
  inquiries, since 2.0 queues them in the same lanes; owner-internal settlement
  polling and motion observation keep their built-in class.
  `docs/migration_2_0.md` maps `Priority` to `SubmissionClass` and explains why
  `Priority::Critical` becomes request-owned safety metadata, and notes that
  `runtime::testing::Priority` has no 2.0 equivalent.

- Restored `image().disable_noise_reduction_2d()` and
  `image().disable_noise_reduction_3d()` on all three noun surfaces (#651).
  The rewrite ledgered `BuiltinCommand::NoiseReduction2d` / `NoiseReduction3d`
  under the single method spellings `set_noise_reduction_2d` / `_3d`, whose
  level newtypes are bounded `1..=5` and `1..=8`. The parameter therefore
  cannot express off, and the `0x00` wire value — produced only by
  `NoiseReduction2D::off()` / `NoiseReduction3D::off()` — was reachable from no
  noun method on any profile: once noise reduction was turned on, nothing short
  of `camera.execute(..)` could turn it back off. 1.x paired each setter with a
  `disable_noise_reduction_2d` / `_3d`. Each off value now has its own ledger
  row, `BuiltinCommand::NoiseReduction2dOff` / `NoiseReduction3dOff`, gated on
  the same `HasNoiseReduction2D` / `HasNoiseReduction3D` markers as the
  setters, so the per-row gates and the cross-surface parity test enforce both
  directions the way they already do for the flip and multicast pairs. The
  frames are `81 01 04 53 00 FF` and `81 01 04 54 00 FF`.
- Restored `image().disable_horizontal_flip()` on all three noun surfaces
  (#635). The rewrite ledgered `BuiltinCommand::ImageFlipHorizontal` under the
  single method spelling `enable_horizontal_flip`, so the noun surfaces only
  ever emitted `ImageMirrorCommand::new(true)`. On a profile with
  `HasImageMirror` but no `HasCombinedImageFlip` — SonyFR7, SonyBRCH900,
  SonyEVIH100 — no noun method could return the mirror to off: `set_flip_mode`
  is gated on the combined marker and rewrites the vertical axis too. 1.x
  paired the two directions. The mirror-off opcode value (`81 01 04 61 03 FF`)
  now has its own ledger row, `BuiltinCommand::ImageFlipHorizontalOff`, so the
  per-row gates and the cross-surface parity test enforce both directions the
  way they already do for the vertical flip and multicast pairs. Like every
  single-axis flip opcode, it invalidates `StateKey::Flip` rather than
  half-setting the pair.
- Restored the 1.x convenience helpers the rewrite dropped, on all three noun
  surfaces (#569). `pan_tilt().up()/down()/left()/right()` are back as thin
  wrappers over `move_direction`; `zoom().set_normalized(UnitInterval)` and
  `set_normalized_in_domain(UnitInterval, ZoomDomain)` make `UnitInterval` a
  real noun input instead of an inquiry-conversion-only type;
  `nd_filter().set_stops(f32)` restores photographic-stop input;
  `motion_sync().set_speed(MotionSyncSpeed)` restores the range-checked speed
  argument; and `menu().toggle_display()` restores the vendor open/close
  control. `AffectedAxes` gains `ALL`, `MOVEMENT`, and the `BitOr` /
  `BitOrAssign` operators, so "wait for everything that moves" is one
  expression again; its representation remains non-empty by construction, and
  `intersection` returns `Option<AffectedAxes>` when two sets may be disjoint.
  `IdleWait` gains `Default`, `From<Duration>`,
  `with_axes`, `with_timeout`, and the named `for_preset_recall` /
  `for_pan_tilt` / `for_zoom` / `for_focus` presets, and `MotionQuery` gains
  `Default` and `From<AffectedAxes>`. `motion().is_moving()` is a
  no-argument query again; the axis-selecting form keeps its 1.x spelling
  `is_moving_axes(MotionQuery)`. `Camera<P>::capabilities()` is back on the
  typed cameras, matching the dynamic projection. `StateCache` grows typed
  getters for all fifteen keys — `auto_slow_shutter()`, `spotlight()`,
  `flip_state()`, `pan_tilt_limits()`, and the rest — each documenting the
  per-key decoding of the previously untyped `[i64; 4]` payload, and a new
  `StateKey::Flip` records the combined horizontal/vertical flip pair (the
  single-axis flip and mirror opcodes invalidate it rather than half-setting
  it). The dynamic noun projection no longer carries
  `#![allow(missing_docs)]`: every method is documented from its async
  counterpart, and the non-ledger convenience wrappers are declared in
  `DYN_NOUN_CONVENIENCE_METHODS` so the closed-projection inventory gate
  still rejects anything undeclared.
- **Restored the owner metrics counters the rewrite dropped, and made the
  retry decision observable** (#571). `MetricsSnapshot` carries `ack_timeouts`,
  `completion_timeouts`, `inquiry_timeouts`, `busy_errors`, `protocol_errors`,
  `retries_scheduled` and `ignored_unmatched_sequenced_replies` again — the
  first numbers a field debugging session asks for in a crate whose failure
  modes are timing- and hardware-dependent. 1.x carried a single `timeouts`
  counter; the 2.0 engine distinguishes the ACK, completion and inquiry
  deadlines, so each is counted separately. `busy_errors` covers the codes the
  scheduler itself treats as transient camera-side backpressure — command
  buffer full (`0x03`), no socket (`0x05`), and not executable in the current
  state (`0x41`) — and `protocol_errors` covers every other error frame.
  1.x bucketed `0x03 | 0x04` as busy instead; `0x04` is this engine's
  cancellation reply, so counting it would make every successful cancellation
  look like camera backpressure, and it is now counted as neither. Both error
  counters count frames as they are decoded, including frames that no longer
  correlate to an active request. `retries_scheduled` counts wherever the
  engine emits a permitted retry, so an eligible sequenced receive-fault retry
  (#565) counts like any other; a raw receive fault while an unacknowledged
  command awaits ACK poisons instead.
- Added `DiagnosticEvent::DeadlineExpired` and `DiagnosticDeadline` (#571). A
  subscriber that needs to know whether an expired deadline led to another
  attempt reads `will_retry` off the event, instead of inferring it from a
  `Transition` plus the absence of a following `RetryScheduled` — which is what
  1.x's `SchedulerAction::Timeout { will_retry }` carried directly. The flag is
  the decision the engine actually took, not the policy that motivated it: a
  policy that permits retrying a deadline still fails the request once its
  attempt or duration budget is spent, and the event reports that honestly.
- Added owner-backed `Session`/`SessionConfig` construction and typed
  `Camera<P>` views for heterogeneous multi-camera sessions.
- Added the final blocking, async, and dynamic noun surfaces with typed
  completion classes, profile capability gates, and shared operation
  lifecycle semantics.
- Added `Error::requires_new_session()`, the spec-normative classifier that
  separates transport-level session death (`ConnectionClosed`, `StreamPoisoned`,
  and the transport/channel-unavailable errors) from the deliberate
  `RuntimeShutdown` (#564). All of these share `ErrorKind::IoClosed`, so
  applications could not tell a field disconnect apart from a shutdown they
  requested without matching implementation details. `true` is positive proof
  that the session is finished and must be rebuilt from the retained
  `SessionConfig`; `false` only means the error alone does not prove it.
- Added a hardware release evidence checklist. Hardware, registry, and
  downstream validation remain `Pending (Not run)` until release owners record
  bench evidence.
- Added the CI leg that runs the shipped test toolkit, and made a filtered test
  run fail when its filter matches nothing (#628). `test-utils` was never
  unioned with a facade in any job — the one `test-utils` leg selects neither
  `blocking` nor a runtime, and the all-features job is a `cargo check` — so 37
  tests existed in the tree and executed nowhere: all eight of
  `tests/issue_566_scripted_error_recovery.rs` (whose header claimed the
  opposite), five in `tests/inquiry_simulator_test.rs`, three in
  `tests/timeout_category_tests.rs`, the twenty `testkit`
  `deterministic_executor` and `scripted_transport` library tests that
  `CONTRIBUTING.md` tells contributors to build on, and one in
  `src/blocking.rs`. A `test-utils,blocking,runtime-tokio` leg in
  `.github/workflows/ci.yml` and `.github/scripts/test-all-features.sh` takes
  the count of never-executed tests from 37 to 0. Separately, every
  name-filtered run in `.github/scripts/miri-tests.sh` and the property-test
  entry in `.github/scripts/test-all-features.sh` now assert that the filter
  selected at least one test: libtest exits 0 on a filter that matches nothing,
  so a renamed module would have turned the whole Miri job green and vacuous.
- Documented the 2.0 request, construction, dynamic API, and release
  contracts.

### Changed

- **Fixed async raw-correlation release arbitration** (#746). A due raw
  release now uses the ordinary ordered boundary selection and fairness ceiling,
  so cancellation, admission (including the Urgent safety lane), control, and
  timer work remain live under a byte flood. An eagerly-idle custom transport
  (`AsyncReceive::NoData` or `Error::Timeout`) now reaches the engine-owned
  retained-prefix grace deadline with bounded polling instead of spinning on a
  left-biased read; the exact no-input fence remains reachable. If another raw
  hold becomes due before the selected release Wake, the owner replaces the
  latched set and earns a fresh receive-first proof before either scope can
  dispatch a successor. These are owner-internal scheduling corrections; the
  documented #713 timeout/diagnostic and live-session behavior is unchanged.

- **BREAKING: built-in profile identity again includes every protocol fact**
  (#751; supersedes #728's runtime-policy override). A runtime `ProfileSpec`
  that claims a built-in `profile_id` must match that profile's transports,
  timing, maximum command sockets, operation-complete and command-cancel
  support, preset-recall axes, and position-inquiry support as well as its
  capabilities, coordinate codec, and envelope. Clear `profile_id` before
  customizing any of those facts; the resulting custom profile cannot project
  a built-in typed facade. In particular, a claimed PTZOptics G2 identity can
  no longer enable and emit its unsupported `81 21 FF` socket-cancel frame.

- Made the production raw-tombstone boundary integration test independent of
  sub-millisecond scheduler timing on Windows (#741). Ambiguous source-only,
  ACK, and socketless-terminal prefixes are now injected at the exact hold
  deadline, then must receive and exhaust the same engine-owned grace interval
  before the successor can write; the runtime contract is unchanged.

- **Policy correction (#753): proportional hardware evidence supersedes
  #738/D8 in #732.** An RC may be published while the hardware checklist
  remains `Pending (Not run)` or `Unverified`, provided its release notes state
  plainly: **"No physical hardware validation has been performed, and no hardware support has been verified for this release candidate."** A stable
  release with major version 2 or higher requires one targeted representative
  pass covering the five concise rows in `docs/hardware_release_checklist.md`,
  with exact firmware and transcript or capture evidence. The checklist records
  only the full `Hardware-tested commit:` SHA, operator/date, evidence index,
  and final sign-off; the release workflow still checks the exact release tag
  and exact release-HEAD CI run and compares source/manifests with the stable
  bench commit. The validator reads that fixed five-row contract directly
  instead of treating arbitrary Markdown as an adversarial evidence format. No
  hardware run is claimed for this RC.

- **Historical, superseded policy (#738 / D8 in #732).** An earlier release
  policy required hardware evidence for every publishable 2.0+ tag, including
  prereleases, and required a 59-row matrix plus an unpublished qualification
  tag and its provenance. That policy was never evidence that hardware had been
  run for this RC; the proportional policy above supersedes it before
  publication.

- **BREAKING: transport deadlines are now valid before I/O begins** (#736).
  `TransportConfig` rejects zero connect/read/write timeouts and durations that
  cannot be added to the platform monotonic clock; an impossible blocking UDP
  receive deadline can no longer invert into an immediate timeout.
  `TransportBusy` documentation now names its actual second cause: a blocking
  operation-handle submission that cannot win the immediate first-dispatch
  boundary, whether because of socket capacity or an earlier normative
  scheduler winner. Its fail-fast scheduling behavior is unchanged. This
  corrects the narrower cause list recorded under #726.

- **BREAKING: bounded blocking transport I/O and owner contract cleanup**
  (#725). `BlockingTransport` now exposes only deadline-bearing
  `send_with_timeout` and `recv_into_with_timeout` operations; the unused
  unbounded receive method is removed, and custom implementations must return
  from both operations within the supplied bound. Built-in TCP, UDP, and serial
  writes install and restore that per-call timeout, keep one deadline across
  partial writes, and serial submission no longer enters an unbounded device
  drain. Zero read/write timeouts are rejected before socket/device I/O,
  including for caller-owned transports;
  a later `Io(InvalidInput)` closes immediately instead of entering the
  transient-fault run, and zero-byte custom receives retain an explicit EOF
  cause. Blocking raw-correlation release is wall-clock bounded instead of
  poisoning after 64 receive turns, verifies actual decoder discard progress,
  and treats one consumed malformed datagram as its input-first fence. The
  pre-ACK drain now has direct transient-fault/no-ordinary-dispatch coverage,
  and the 1.x parity guide records 2.0's sustained-fault close boundary.

- **Hardened the final engine correlation boundaries** (#724). An ACK-bearing
  raw request remains open during its bounded late-ACK window, so an
  attributable ACK is accepted consistently with or without later cancel
  intent; displaced and non-ACK-capable holds remain inert. Once ACK has
  established an exact socket, cancellation intent, a successful cancel write,
  or a failed datagram cancel write can extend but never shorten the original
  command completion deadline. A compatible failed stream write still poisons
  even when its result arrives after the request budget. Retuning now runs the
  production debug invariant hook, `AwaitingCompletion` and raw
  uncorrelatable-shape exclusivity have explicit audits, and the shared
  invariant generator now covers `CompletionOnly`, `NoReply`, raw
  quarantine/tombstones, strict poisoning, and single-flight inquiries with
  coverage floors. The architecture transition table and ambiguity-timing
  rustdoc record these settled rules.

- **BREAKING** (#729): Collapsed the content-identical `raw::Spec` into the
  canonical `raw::Policy` and made the two hidden settlement-plan structs
  owner-private. The per-operation `*_with_submission_class` family is replaced
  by one `with_submission_class` camera-view adapter shared by typed and dynamic
  facades. Runtime profiles now expose `ProfileSpec::name()`, raw target
  mismatches name the selected camera instead of the internal `write_into`
  hook, and receive-side normalization no longer produces a doubled
  `Connection closed:` prefix. Blocking `Session` and borrowed `Camera` views
  are now `Send + Sync`; their internal mutex preserves fail-fast
  `TransportBusy` turns, while the usage guide documents external
  `Mutex<Session>` serialization and the async noun-accessor binding idiom.
  Standard `Connect::open_tcp` / `open_udp` and `CameraConfig::open` /
  `open_async` now return the profile-bound `CameraSession<P>` directly.
  `Connect::open::<P>(TransportOptions)` adds the runtime-selected TCP/UDP form
  without leaking `SupportsTcp` / `SupportsUdp` into generic signatures.
  Serial and caller-owned transports retain the multi-target `Session` plus
  `camera_for` model.

- **BREAKING** (#726), tracked in the pre-lock audit #729: Made the public failure model match the owner
  verdicts before the 2.0 API lock. `ErrorKind::Unconfirmed` now classifies both
  `UnsequencedCommandUnconfirmed` and `CancellationUnconfirmed`; neither
  recoverable per-request ambiguity masquerades as a closed connection.
  Construction-only `strict_unconfirmed_poison` moved from
  `OperationalTuning` to
  `SessionConfig::with_strict_unconfirmed_poison` and the matching
  `CameraConfig` builder, so every remaining tuning field can be replaced at
  runtime without rejected policy values or synthetic readback reinjection.
  `TransportBusy` now documents its two blocking-only causes: owner re-entry
  and a genuine first-dispatch socket-capacity collision. The `error` module
  publishes the canonical event × envelope × transport recovery table and the
  migration guide links to it. This supersedes the interim #631/#671/#718
  wording that placed immutable policy inside live tuning.

- **Response deadlines now have an explicit inclusive wire boundary** (#731).
  A correlated ACK, completion, or inquiry reply sampled exactly at its
  response deadline wins; the same frame sampled strictly later is ignored as
  stale before the due transition and cannot revive or mutate the expired
  request. An overdue request does not make a correlated frame for an unrelated
  live request stale. This records the strict-late behavior introduced while
  the 2.0 owner-turn ordering was hardened and pins equality and one-nanosecond-
  late outcomes across raw and Sony response shapes.

- **BREAKING** (#727): Collapsed the byte-identical brightness direct surface
  onto its one canonical spelling. Use `Brightness::SetLevel` and
  `brightness_set`; `Brightness::Direct`, `brightness_direct`, and
  `BuiltinCommand::BrightnessDirect` are removed. The interim RC name
  `FrameSequence::Lower16` is renamed `MaybeTruncated`, accurately describing
  the uncertainty of any Sony reply whose upper sequence half is zero.
  Pan/tilt public and profile-specific position/limit requests now lower through
  `PanTiltProfiled` as their sole wire encoder, with no byte change. Owner
  response routing also validates the source once and parses the borrowed
  payload directly instead of rewriting a `SmallVec` scratch copy.

- **BREAKING** (#714): A raw command left in lost-ACK quarantine now gives an
  ordinary blocking submission a bounded correlation wait through that
  predecessor's ambiguity deadline instead of `TransportBusy`; the async owner
  retains the same queued release. Intrinsically `Urgent` stops bypass the
  pre-ACK single-candidate gate and the blocking ACK drain, while still
  honoring command pacing and real socket capacity. If that creates two open
  raw candidates, an ACK/error binds to neither rather than being guessed by
  recency, and either command may report `UnsequencedCommandUnconfirmed` even
  though the stop reached the wire. Two-socket contention and blocking
  re-entrancy remain `TransportBusy`; blocking/async differential transcripts
  and lost-ACK public-facade regressions cover the boundary.

- **BREAKING** (#712): Matched raw inquiry replies now release their
  single-flight lane immediately instead of installing every profile's
  one-second pre-ACK ambiguity hold. Only timeout, terminal error, or retry
  release retains a late-reply hold; it uses the new validated
  `ProfileTiming::raw_inquiry_reply_skew` fact (required by
  `ProfileTimingBuilder`, and never greater than minimum inquiry spacing) and
  blocks only a same-target inquiry. ACK-bearing commands and `Urgent` stops
  remain eligible, and an inquiry no longer starts the urgent command-pacing
  clock; consecutive commands/cancellations still honor physical pacing.
  Blocking and async public-facade probes now require six PtzOptics G2 raw
  position replies at at least 5 Hz and inquiry-to-stop wire latency below 50
  ms. Public API snapshots regenerated.

- **Changed named raw ACK socket reuse** (2026-09-02; #721; supersedes the raw
  behavior recorded under #565 and narrows #682). A raw ACK naming a socket
  still owned locally treats the camera's assignment as authoritative. The
  stale owner relinquishes that socket and enters an inert, unkeyed ambiguity
  quarantine; the new request owns the named socket, emits cancellation for
  that socket, and receives its completion there. The displaced request fails
  `UnsequencedCommandUnconfirmed` at its ambiguity deadline instead of stealing
  the successor's completion. Sequence-correlated Sony compatibility retains
  the bounded #620/#682 other-socket fallback.

- **BREAKING** (#716): Static `camera.exposure().mode()` and `.set_mode(...)`
  now require `HasExposureMode`. Every built-in profile except `SonyFR7` emits
  the marker and a matching nonempty shared-mode inventory. Dynamic exposure
  methods remain available on the erased facade, but reject before encoding
  unless both typed support and a nonempty documented mode inventory are
  present. R11 and R12 restore the BRC-H900/BRC-300 operations that were
  accidentally narrowed during review; Nearus follows BRC-300, Generic VISCA
  keeps its Sony-standard compatibility contract, and EVI-H100 retains its 1.2
  breadth pending the direct R8 line-item audit.

- **BREAKING** (#716): Sony FR7 is removed from the shared typed
  `HasIrisControl` surface after revalidating its primary command list. FR7
  documents a distinct vendor-relative `7E 04 4B` iris Up/Down family and
  `05 34` Auto Iris inquiry, not the shared `04 39` AE-mode command/inquiry
  family, standard absolute Iris Direct command, or `09 04 4B` position inquiry
  that the shared typed API requires. Shared AE modes and their inquiry now
  reject before encoding on FR7; the documented vendor frames remain available
  through the raw-command escape hatch until they receive separate typed
  models. The standard iris inquiry parser now preserves both position nibbles
  in its raw response value.

- **BREAKING** (#716): The standard `09 04 2B` iris auto/manual-status inquiry
  is split from `HasIrisControl`. `iris_control()` now requires
  `HasIrisControlInquiry` / `TypedSupportSurface::IrisControlInquiry`; no
  built-in profile grants that new surface. Every built-in except `SonyFR7`
  retains `HasIrisControl` for standard iris reset/up/down/direct control and
  the distinct `09 04 4B` position inquiry. Downstream profiles may opt into
  the status inquiry only with exact model-specific source evidence.

  The profile capability delta below is relative to the 1.2.0 release branch
  after #733. “Split” means 2.0 replaced one broad marker with narrower markers;
  it is not counted as a hardware capability removal when the same operations
  remain reachable.

  | Profile | 2.0 capability delta from 1.2.0 | Source / decision |
  | --- | --- | --- |
  | `PtzOpticsG2` | No supported operation removed. Shared AE/iris are retained under explicit `HasExposureMode`/`HasIrisControl`; broad NR permission is split into 2D/3D inquiry and control markers, and the vendor command families gain explicit markers. | R1 and R14. |
  | `PtzOpticsG3` | No supported operation removed. Shared AE/iris are retained; NR permission is split; vendor command families gain explicit markers. | R10 and R14. |
  | `PtzOptics30X` | No supported operation removed. Shared AE/iris are retained; NR permission is split; legacy focus-zone inquiry and USB-audio permission are explicit. | R1, with R14 scoped to the legacy G2/Gen-2 model family by R15. |
  | `SonyFR7` | Carries forward the #733 release correction: no shared `HasExposureMode`/`HasIrisControl`, brightness, focus-zone, shared autofocus-sensitivity, shared noise-reduction, or picture-effect surface. Model-specific spotlight, push-AF/MF, variable-ND, and variable-speed support remain separately typed. | R7; its iris family is vendor-relative `7E 04 4B` with `05 34` Auto Iris, not the shared family. |
  | `SonyBRCH900` | Shared AE and `HasIrisControl` are retained/restored. `HasBrightnessControl`, `HasTally`, aggregate/shared `HasNoiseReduction` plus its 2D/3D inquiry markers, and `HasPictureEffect` are removed; their shared command rows are not established for this model. | R11 lines 706–717, 1003, and 1012 establish AE/iris; the audited R11 list does not establish the removed shared families, including the FR7 red/green tally family. |
  | `SonyEVIH100` | Shared AE and iris remain available (AE now has an explicit marker). The 1.x aggregate noise-reduction inquiry marker has no 2.0 profile-specific replacement. | R8 is the model authority; D4 in #716 preserves the 1.2 AE/iris breadth pending a direct line-item audit. |
  | `SonyBRC300` | Shared AE and iris are retained/restored. The blanket 1.x `HasImageProcessing` grant is removed because no BRC-300 image subcontrol is established. | R12 lines 440–454 and 609–617 establish AE/iris; the audited R12 list does not establish the broad image noun. |
  | `NearusBRC300` | Shared AE and iris are retained under its BRC-300 compatibility contract; its sourced saturation/image surface remains. | R12 plus the profile's explicit BRC-300 compatibility assumption; vendor-only exposure extensions remain withheld. |
  | `GenericVisca` | Shared AE and iris are retained under the profile's “assume the Sony standard set” contract. The blanket 1.x `HasImageProcessing` grant is removed because an unknown camera supplies no image-subcontrol evidence. | Standard Sony rows in R11/R12 plus the documented Generic VISCA compatibility policy. |

- **BREAKING** (#718): With `serde`, `CapabilityRange` now rejects unordered
  endpoints (`min > max`) during deserialization. Validated public scalar
  wrappers and `visca_range_type!` values now deserialize through their checked
  `TryFrom`/`new` paths, rejecting out-of-range scalar values instead of
  constructing an invalid wrapper.

- **BREAKING** (#718): The phase-4 public-surface inventory records the
  remaining source-visible delta that earlier snapshot regenerations omitted.
  The migration guide has a destination for every cluster in this table.

  | Public surface cluster | 2.0 contract |
  | --- | --- |
  | Pan/tilt coordinates | `PanTiltPosition`, `PanTiltPositionRaw`, `MovementTolerance`, `PanTiltExt`, inquiry payloads, `ProfileSpecBuilder::pan_tilt`, `Capabilities::{pan_range,tilt_range}`, and all nine built-in `PAN_RANGE`/`TILT_RANGE` constants move from `i16` to `i32`. `Error::CameraMoving` was widened in the intermediate snapshot and then removed under #722. Each profile now also exposes its selected `PAN_TILT_WIRE_CODEC`. |
  | Operation-returning controls | Movement and other lifecycle-bearing noun calls return a `#[must_use] Result<Operation<K>>` (or an async future yielding it), not a bare completion result. Hold the handle and choose `applied`, `settled`, `cancel`, or `detach`. |
  | Optional command families | New explicit markers gate the formerly broad methods: `HasExposureMode`, `HasIrisControlInquiry`, `HasFocusZoneInquiry`, `HasNoiseReduction2DControl`, `HasNoiseReduction3DControl`, `HasPtzOpticsAntiFlicker`, `HasPtzOpticsMulticastStreaming`, `HasPtzOpticsNdiQuality`, `HasPtzOpticsPresetRecallSpeed`, `HasPtzOpticsSettingsSave`, `HasSonyAutoSlowShutter`, `HasSonySpotlight`, and `HasUsbAudio`. This covers `advanced().multicast_*`/`set_ndi_quality`/`usb_audio_*`, preset recall speed, settings save, flicker/anti-flicker, auto-slow-shutter, spotlight, focus-zone, exposure-mode, iris-status, and NR control. |
  | Fallible framing inputs | `DirectMenuControl::new` and `Envelope::frame_into` return `Result`; callers propagate validation failure. The raw `Policy`/`Spec` constructor changes are recorded under #678/#679. |
  | Normalized zoom provenance | `ZoomTarget` retains an optional `ZoomDomain`; construct raw targets with `ZoomTarget::new` and normalized targets with `ZoomTarget::from_normalized` instead of relying on the former one-field tuple shape. |
  | Async serial runtime pairing | `SerialTransport` moves from an associated type declared by `RuntimeSerial` to `Runtime`; `RuntimeSerial` remains the connector extension. Runtime implementors provide the associated type on the base trait when Tokio serial is enabled. |
  | Removed ambiguous image/NR vocabulary | `Resolution*`, `BlackWhite*`, the five unsourced named picture effects, aggregate NR inquiries/types/accessors, and the aggregate NR marker/serde tag are removed as detailed under Removed and #715. |
  | Removed lifecycle/helper vocabulary | The withdrawn `mode`/timeout/retry internals, `ClosedSession`, `ResponseFuture`, `RawSender`, `CachedFlipState`, `PanTiltLimits`, `BackoffStrategy`, `RetryAttempt`, `submit_continuous`, `CommandBehavior`, and `InquiryResponseSpec` have no name-preserving 2.0 alias; use the owner session, operation, cache-view, tuning, and typed request contracts documented in the migration guide. |
  | Root/prelude aliases and features | The nine legacy `*Cam<T>` aliases and broad prelude contents are removed in favor of explicit `Camera<P>`/`blocking::Camera<P>` and supported root/module imports. `transport-serial` now enables `blocking`; async serial remains `transport-serial-tokio`. |

- **BREAKING** (#718): The noise-reduction inquiry and control permissions are
  now independent (2026-09-02; supersedes the combined-gate wording under
  #651). `HasNoiseReduction2D` and `HasNoiseReduction3D` remain inquiry markers;
  `HasNoiseReduction2DControl` / `HasNoiseReduction3DControl` and their
  `TypedSupportSurface` variants gate `set_noise_reduction_2d_mode`, the 2D/3D
  level setters, and both disable helpers. All four permissions are granted
  only to `PtzOpticsG2`, `PtzOpticsG3`, and the legacy
  `PtzOptics30X` profile. Aggregate NR aliases and the aggregate serde tag stay
  removed; use the dimension-specific APIs or a model-evidenced raw request.

- **BREAKING** (#718): `OperationalTuning::strict_unconfirmed_poison` is a
  construction-only policy (2026-09-02; supersedes the mutable whole-replacement
  wording under #631). Live `set_tuning` replaces only runtime-mutable fields;
  leaving this field unset preserves the session policy, while explicitly
  setting either `true` or `false` at runtime is rejected without changing the
  installed tuning.

- **Changed raw receive-fault recovery** (#718) (2026-09-02; supersedes the
  earlier #565 prose). A transient receive fault never authorizes replay of an
  unsequenced command. By default the request remains awaiting ACK and reaches
  the #671 per-request unconfirmed outcome only if its ACK deadline expires.
  `strict_unconfirmed_poison` may instead poison immediately when no cancel is
  recorded; a cancellation-driven late-ACK state follows its own ambiguity
  deadline. A read proving transport closure is normalized to
  `ConnectionClosed` with its cause retained.

- **Changed the replacement-session classifier** (#718) (2026-09-02;
  supersedes the broad #564 list). Only reachable terminal session outcomes—
  `ConnectionClosed` and `StreamPoisoned`—return
  `requires_new_session() == true`. `RuntimeShutdown` and the live-session
  per-request `UnsequencedCommandUnconfirmed` outcome return `false`; removed
  channel/socket-manager variants no longer inflate the documented true set.

- **Reaffirmed the executable 1.x parity gate without rewriting #676** (#718)
  (2026-09-02). The required corpus remains under
  `.github/behavioral-parity-1x/`, executes every mapped test, pins source/path/
  command/envelope/profile/receipt evidence, and requires every intentional
  waiver in this changelog. `docs/behavioral_parity_1x.md` is the human decision
  record; direct v2 regressions and goldens are the production evidence. This
  supersedes later prose that incorrectly reduced #676 to a historical guide.

- **Recorded the two formerly local review decisions on their issue trails**
  (#718) (2026-09-02). The bounded ACK-drain clarification is attached to
  [#673](https://github.com/GrantSparks/grafton-visca/issues/673#issuecomment-5508129187).
  The former 64-turn partial-prefix rule and its #713 wall-clock supersession
  are attached to
  [#713](https://github.com/GrantSparks/grafton-visca/issues/713#issuecomment-5508129430).

- **Breaking wire corrections versus 1.x** (#715). The phase-4 encoder audit
  originally compared 491 boundary probes against the pinned 1.2 oracle
  `6c7a9d3783861189745536372c4d21de24d4252d`, then added three v2-only 2D-NR
  mode rows for a 494-row snapshot. #727 removed the seven redundant
  `Brightness::Direct` probes when that byte-identical public variant was
  collapsed, leaving 484 comparable rows plus the three v2-only rows in the
  current 487-row snapshot. The original audit found 31 changed output rows;
  the current fixture retains 29 because its two valid Bright Direct rows are
  among those removed. Every difference remains accounted for below. The
  behavioral-parity waiver is `source-backed-wire-corrections`. A checked-in
  literal snapshot now covers every one of the 149 `BuiltinCommand`
  semantic-ledger rows and every generated queryable inquiry, so a new command
  or a one-byte change fails CI until the baseline is explicitly reviewed.

  | Affected audit rows | 1.x behavior | 2.0 behavior | Source / decision |
  | --- | --- | --- | --- |
  | 3 autofocus-sensitivity settings | Low/Normal/High sent `04 58 00/01/02`. | Low/Normal/High send `04 58 03/02/01`. | [PTZOptics inquiry table §7.10 / R1](docs/visca_reference.md#710-ptzoptics-inquiry-reference). |
  | 2 valid Bright Direct probes | Sent the relative-control opcode `04 0D`. | Sends direct opcode `04 4D`. | [Bright Direct erratum §7.5 and Sony R8](docs/visca_reference.md#75-exposure). |
  | 9 valid UpRight limit set/clear probes | Encoded corner `03`. | Encodes corner `01`. | [Pan/tilt table §7.6](docs/visca_reference.md#76-pantilt), corroborated by R1, R6, and R12. |
  | `FocusZoneInquiry` | `09 04 3C`. | `09 04 AA`. | [PTZOptics inquiry table §7.10 / R1](docs/visca_reference.md#710-ptzoptics-inquiry-reference). |
  | `PictureEffectInquiry` | `09 04 32`. | `09 04 63`; the conflicting unsourced resolution interpretation is removed. | [Image processing §§7.8, 7.10 / R1](docs/visca_reference.md#78-image-processing). |
  | `UsbAudioInquiry` | `09 04 7A`, with a mismatched on-value convention. | `2A 02 A0 04`; replies use `02 = on`, `03 = off`. | [UAC rows §§7.9, 7.10 / R1](docs/visca_reference.md#79-flip-osd-ndi-multicast-and-uac). |
  | 6 trailing-`FF`/framing probes | Preset `255` and Direct Menu data ending in `FF` lost the real terminator; `FF 81` could form a second addressed frame. | A data byte of `FF` is followed by a distinct terminator, and Direct Menu rejects `FF` followed by a VISCA address. | Sony framing [§5.2 / R7](docs/visca_reference.md#52-sony-visca-over-ip-mode) and #683. |
  | 2 extended tilt-speed probes | `TiltSpeed` rejected `15`–`18` globally. | The value type admits `00`–`18`; preparation still enforces each profile's range (`14` for PTZOptics, `18` for BRC-300). | [Pan/tilt range note §7.6 and Sony R12](docs/visca_reference.md#76-pantilt). |
  | 6 2D/3D NR value/error probes | Level `0` was rejected and out-of-range diagnostics reported a minimum of `1`. | Level `0` is the documented off value; the domains are `0`–`5` (2D) and `0`–`8` (3D). | [NR command rows §7.8 / R14](docs/visca_reference.md#78-image-processing). |
  | 3 Sony-over-IP payload types (outside the original 491 encoder rows) | Device setting, control command, and control reply used `01 02` / `01 20` / `01 21`. | The payload types are `01 20` / `02 00` / `02 01`. | Sony framing [§5.2 / R7](docs/visca_reference.md#52-sony-visca-over-ip-mode). |

  The Sony payload-type row sits below the encoder layer and therefore is not
  counted among the 31 comparable built-in rows. It shares the same parity
  waiver and has its own literal round-trip pin.

  **Persisted autofocus values need migration.** `AutoFocusSensitivity as u8`
  was `Low=0`, `Normal=1`, `High=2` in 1.x; it is now the actual wire domain
  `Low=3`, `Normal=2`, `High=1`. Serde's named values remain stable, but a
  database or config that stored the old integer cast must translate by the
  semantic setting, not feed that integer to the 2.0 decoder (`0→Low/3`,
  `1→Normal/2`, `2→High/1`).

  R12 also settles the separate BRC-300 review question: absolute/relative
  position frames contain one speed byte followed by fixed `00`, five signed
  pan nibbles, and four signed tilt nibbles. The 2.0 codec is retained; because
  the public request has separate pan/tilt speed values but this frame has one
  `VV`, unequal values are rejected. Exact profile-path position and limit
  vectors pin that decision.

- Consolidated the engine's owner-specific no-due/no-dispatch entry points into
  one internal, runtime-neutral `EngineTurn` policy (#723). Async and blocking
  input batches, standalone write results, deadline-only waits, and ordinary
  scheduler turns now select the same `COMPLETE`, `DEADLINES_ONLY`, or
  `INPUT_ONLY` tail instead of calling feature-gated engine methods. The engine
  has no production `cfg(feature = ...)` paths, and the blocking-only build
  still links no async runtime or executor. Blocking transport closes and
  framing failures now enter the engine through the same typed
  `ShutdownReason::TransportClosed` / `FramingFailure` inputs as async; the
  duplicate `Input::Close` / `Poison` vocabulary is removed. A deadline-bound
  blocking submission that expires before its first write is now terminalized
  even when ordinary queueing was allowed, so it cannot return `Timeout` and
  then write as an unobserved orphan in a later owner turn. Both shells now use
  one executor-free `RawReleaseTurn` for release-set latching and retained-prefix
  waits; its async no-input fence is keyed to that same typed set. Async raw
  stream release no longer poisons after an arbitrary 64 retained-input turns:
  every discard must instead make measurable decoder progress, matching the
  blocking owner's progress-based release contract. Both shells also use
  one shared idle-receive run: an immediately returning no-data blocking driver
  receives the same escalating 10–250 ms, next-deadline-clamped pacing as async
  instead of hot-spinning the caller thread. Every blocking-owner timestamp and
  pacing wait now passes through one private, std-only monotonic-clock seam;
  production keeps the system clock while deterministic tests advance virtual
  time without sleeping. The async owner's 90 inline characterization tests are
  now divided into release-boundary, fairness, fault, lifecycle, and receipt
  modules, and its three duplicate raw-boundary fake-driver families share one
  configurable scripted harness. This is an internal architecture change with
  no public API change.

- **BREAKING: unified raw uncertainty behind one keyed hold table**
  (2026-09-02; #723; supersedes the live late-ACK/quarantine wording under
  #724, #721, and #718). `Socket(S1|S2)`, `PreAck`, `InquiryUnkeyed`, and
  `AllResponses` are now the only bounded raw-correlation hold scopes; overlaps
  extend one target/scope entry and erase conflicting owner identity instead of
  choosing by recency. Once an uncancelled raw ACK, completion, or active-budget
  deadline makes the result unconfirmable, the request immediately reports
  `UnsequencedCommandUnconfirmed` and is removed; its inert hold filters late
  input and gates only compatible successors until expiry, but cannot consume a
  response or be cancelled. A displaced raw socket owner follows the same
  immediate-terminal rule. Real cancellation remains a live lifecycle:
  pre-socket intent may keep `AwaitingAck` open to its ambiguity deadline, while
  an emitted socket cancel uses `AwaitingCancellationResolution`, which is now
  invalid with `CancelState::None`. The obsolete engine phase and public
  `DiagnosticPhase::AwaitingLateAck` variant are removed, and all three public
  API snapshots are regenerated.

- **Breaking: the custom-transport `FrameMeta::sequence` field changed type**
  (audit #685; design decision D16). `transport::FrameMeta::sequence` is now
  `Option<FrameSequence>` instead of `Option<u32>`, and the new public
  `transport::FrameSequence` enum — `Full32(u32)`, `MaybeTruncated(u16)`, with a
  `value()` accessor — preserves whether a Sony reply carried a full 32-bit
  sequence or only a potentially truncated low 16 bits, so the engine applies
  its collision-safe fallback instead of trusting a zero upper half. The
  `Envelope` trait is sealed, so there are no out-of-tree implementations; the
  break falls on advanced callers who read `FrameMeta::sequence` from the public
  `Envelope::extract_with_meta` / `frame_into` methods (and the `RawVisca` /
  `SonyEncapsulated` inherent forms), who now match on `FrameSequence` or call
  `.value()` instead of using a bare `u32`. Ordinary construction and the
  built-in transports are unaffected.
- **Finalized submission-QoS semantics: an override can never demote the urgent
  lane** (#630, #679; decision D1; supersedes the interim #656 rule). The public
  QoS API is `SubmissionClass`, which exposes only the lower three dispatch
  lanes; `ControlClass::Urgent` is request-owned safety metadata. The final rule
  is that **no public route — a per-handle default, a per-call override, or a raw
  policy — can demote a request the crate classifies `Urgent`, nor manufacture
  the urgent lane.** This consciously reverses the short-lived #656 preview rule,
  under which an explicit per-call override could demote `Urgent`; closing that
  route means neither an accidental handle configuration nor a deliberate
  override can weaken STOP safety. `docs/migration_2_0.md` states the final
  `Priority` → `SubmissionClass` mapping.
- **Documented the async `shutdown` / `close` lifecycle distinction** (decision
  D14; previously disclosed only in the design self-review). `shutdown` is the
  idempotent, non-joining signal — safe to call repeatedly and after
  `RuntimeShutdown`, performing no second I/O — while the consuming `close` is a
  deterministic transport-teardown barrier: it waits until the sole owner has
  finished its boundary drain and dropped its driver/transport (without promising
  an executor-specific task join), maps an explicit `RuntimeShutdown` result to
  success, and preserves a transport or poison cause that won the source
  ordering. `docs/migration_2_0.md` records the distinction a lifecycle-sensitive
  caller feels.
- **Documented the operational-tuning "more conservative only" ratchet**
  (decision D15; previously disclosed only in the design self-review).
  `OperationalTuning` may only make a validated profile's timing facts *more*
  conservative: an override that would undercut a profile's category deadline,
  its `ack_timeout` floor, or a pacing minimum is rejected. This extends spec
  §102's "more conservative only" rule — which by its wording constrains pacing
  alone — to timeout durations as well, and so consciously removes the 1.x
  capability to install a *shorter*, fail-fast timeout below the profile value.
  `docs/migration_2_0.md` records the row a 1.x user feels.
- **`read_timeout` and `write_timeout` now take effect on async sessions**
  (#675), superseding the earlier 2.0-preview behavior in which both knobs were
  silently ignored on every async transport (only the blocking sockets applied
  them). The runtime-agnostic async transports carry no timer of their own, so
  the async owner now enforces both around the transport itself: each read is
  bounded by `read_timeout` and, if it elapses, is treated as an idle no-data
  receive (nothing was consumed); each write is bounded by `write_timeout` and,
  if it elapses, is abandoned as a failure under the transport's send semantics
  (stream poison, or datagram per-request failure). The defaults are unchanged
  (5 s each). An async application that set a long or short timeout expecting it
  to matter now gets that behavior; an application that relied — knowingly or
  not — on async reads/writes never timing out should set the values it wants
  explicitly. A custom `AsyncTransport` should be cancellation-safe, since a
  timed-out read/write future is dropped; futures built from the standard async
  socket readers/writers already are. This is a behavioral fix to a documented
  knob, not a new API; the `AsyncTransport` trait docs now state the contract.
- **The raw escape hatch now refuses owner-only wire primitives and the urgent
  safety lane** (#678, #679), closing two ways ordinary `execute`/`inquire`/
  `submit` traffic could reach owner-only behavior. `raw`'s wire validation
  previously checked only length, the header address byte, and the trailing
  `0xff`, so a caller could submit a socket cancel (`8x 2y ff`) or a per-camera
  interface clear (`8x 01 00 01 ff`) through `camera.execute()`; the socket
  cancel could cancel an *unrelated* operation's socket (a victim `FocusStop`
  came back `CommandCanceled`), and the interface clear reset the shared command
  buffer — the exact outcome `docs/request_semantics.md` said was impossible.
  Both shapes are now rejected at construction (the broadcast address-set form
  was already refused by the target-address check), so `raw::Plain::new`,
  `raw::Inquiry::*`, `raw::Targeted::new`, and `raw::AppliedOnly::new` return
  `Error::InvalidRequest` for them; a legitimate custom frame (including USB
  audio, whose command byte `0x2a` sits in the cancel nibble range but is not
  the 3-byte cancel frame) is unaffected. Separately, `raw::Policy::new` and
  `raw::Spec::new` — public `const fn`s that previously accepted any
  `ControlClass` — now **return `Result` and reject `ControlClass::Urgent`**
  (the two constructors changed from `-> Self` to `-> Result<Self>`, and the
  four `raw::*::new` constructors propagate that error). Urgent is FIFO within
  its class and bypasses admission backlog, so a raw flood in that lane delayed a
  genuine `PanTiltStop`; a raw caller who needs preemption issues the typed stop
  (`pan_tilt().stop()`, and the like), which the crate classifies urgent on the
  caller's behalf. This corrects the #630 entry above, `docs/migration_2_0.md`,
  and `docs/architecture_inventory.md`, which stated unqualified that ordinary
  work could not reach the safety lane while this raw path was open. The
  `api/2.0.0-rc.1/*.txt` snapshots are regenerated for the two changed
  signatures.
- **Restored the 1.x acknowledgement default and documented the inquiry
  deadline** (#689), superseding the 2.0-preview timeout defaults. Every
  built-in profile shipped an `ack_timeout` of 100 ms (150 ms and 200 ms on two
  Sony profiles) — as much as 5× tighter than 1.x, whose `TimeoutConfig` default
  and actual scheduling deadline were both 500 ms — so ordinary network jitter
  tripped a command far more readily than under 1.x. All nine built-in profiles
  now use the 1.x 500 ms acknowledgement default again, as an interim value; the
  final per-profile numbers are to come from the hardware pass. Because an
  operational override may only widen a profile deadline and never undercut it,
  raising this floor also means an `ack_timeout` override below 500 ms is now
  rejected where the tighter preview default would have accepted it. The
  inquiry-response deadline, by contrast, is a genuine documented 2.0 change and
  not a restoration: 1.x inquiries had no dedicated deadline and used the 5 s
  `Quick` category budget, while 2.0 gives inquiries their own deadline, held at
  an interim 1 s pending the same hardware pass. That divergence is recorded in
  the parity corpus (`tests/fixtures/1x_oracle/manifest.json`) as the
  `timeout-category-defaults-selection` row, reclassified from `preserved` to
  `intentional-change` under the new maintainer-ratified waiver
  `inquiry-deadline-interim-default`; a new `v2-profile-default-deadlines` test
  pins both defaults on every profile so neither can drift unnoticed. Since #671
  a deadline trip fails only the one request, not the session. See
  `docs/migration_2_0.md` for the row a 1.x user feels.

- **A raw command that cannot be confirmed now fails per request instead of
  poisoning the whole session** (#671), superseding the earlier 2.0-preview
  behavior in which a lost ACK/completion datagram, a transient receive fault
  while a raw command awaited its ACK, an unresolved cancellation, or an active
  retry-budget expiry ended the entire session with
  `UnsequencedCommandUnconfirmed`. That preview rule reversed the review-1
  mandates #565 (transient faults must not poison) and #566 (movement/preset
  commands survive a lost ACK) on 7 of 9 shipped profiles; this restores them.
  By default the engine now fails only the affected command with
  `UnsequencedCommandUnconfirmed` — a per-request outcome the session survives —
  and quarantines the correlation still at stake (its owned socket, or its place
  as the sole unacknowledged raw command) until the ambiguity deadline, so a late
  ACK or completion is ignored rather than misbound to a later command. The
  session and every unrelated request keep running, and the "never blindly replay
  an unconfirmed raw command" principle is kept in full. A transient receive
  fault no longer terminalizes an in-flight raw command at all: it rides to its
  own ACK deadline. Sony same-sequence retry and conclusive-rejection retry
  (buffer-full `0x03` / no-socket `0x05` / movement `0x41`) are unchanged. The
  whole-session poison is retained behind the new opt-in
  `OperationalTuning::strict_unconfirmed_poison` (default off), which surfaces its
  session kill as `StreamPoisoned`. Consequently `UnsequencedCommandUnconfirmed`
  now reports `requires_new_session() == false` (a live session must never hand a
  caller a replacement-session verdict); a raw integration that reconnected on
  this error should now retry on the same session. Ratifies design-review
  decision D8. See `docs/migration_2_0.md` for the row a raw user feels.

- **Restored the #620 bounded other-socket ACK fallback** (#682). At the earlier
  2.0-preview head an ACK naming a socket another request still owned returned
  `SocketConflict` and left the command wedged on `AwaitingAck`, which — because
  the ACK deadline is what #671 poisoned on — turned a single lost completion
  frame (the camera then reuses the socket) into a session poison. The named-ACK
  fallback to the target's other free socket is restored: the ACK's candidate is
  uniquely identified before assignment, so the fallback cannot mis-attribute it;
  it only keeps the next command from wedging. Composed with the #671 model, no
  cascade to session death remains.

- **Ratified all three 1.x behavioral-parity waivers and hardened the gate that
  records them** (#676, ratification per #692). The parity corpus
  (`tests/fixtures/1x_oracle/manifest.json`) marks three behaviors as
  intentional 2.0 changes rather than preserved 1.x contracts, and those
  waivers were originally self-approved in the same commit that introduced the
  behavior. All three are now maintainer-ratified. Two were sound as written:
  - `deterministic-equal-jitter` supersedes 1.x's exact, jitter-free
    exponential backoff: 2.0 starts at a 50 ms delay and applies deterministic
    equal jitter within a bounded ceiling, so retries stay reproducible but no
    longer synchronize across cameras.
  - `evidence-based-raw-correlation` supersedes 1.x's temporal
    command-completion fallback on the raw envelope: raw VISCA carries no
    request identity, so a raw command keeps one unacknowledged candidate per
    target and never attributes an ACK or error by FIFO or recency.

  The third waiver, `evidence-bounded-retry`, is **now ratified as well** (per
  #692), rewritten under #671 to describe the shipped per-request failure model:
  an ambiguous successfully sent raw command is never replayed and, by default,
  fails only that one command with `UnsequencedCommandUnconfirmed` while the
  session survives (the `strict_unconfirmed_poison` opt-in instead poisons the
  whole session). Retry counts stay category-based and the single
  admission-to-terminal budget is unchanged. See `docs/behavioral_parity_1x.md`.

  The gate itself was advisory and is now enforcing (#676): it runs each mapped
  `cargo test` and asserts every mapped symbol actually executed (not filtered,
  ignored, or emptied by a `mod tests` rename); it pins the required family set
  and the per-row transport `envelope`/`profile`/`receipt_class` in the
  validator and checks each against the test body, so a raw→Sony substitution
  is a visible, checked diff; and it requires every approved waiver id to appear
  in this changelog, which is what this entry provides. No library API changes.
- **The three noun facades are generated from one typed registry** (#617).
  `command::surface` and the async, blocking, and object-safe `Dyn*` facades now
  consume the same `src/noun_table.rs` registry. Request expressions are
  anchored to concrete request types; canonical `BuiltinCommand` IDs and the
  broadcast/cancellation exceptions are explicit; and independent wire-level
  tests pin the expected VISCA frames. Maintaining the surface requires one
  noun-registry row plus the separate semantic `BuiltinCommand` classification.
  **There is no public API change**: the pinned `api/2.0.0-rc.1/*.txt`
  snapshots regenerate byte-identically on all three legs, which is the machine
  proof that every signature, bound, and cfg gate survived. Rendered
  documentation does change: rustdoc is now a per-row attribute, so the three
  surfaces can no longer document the same method differently, and the 94
  method pairs whose prose had drifted are unified on one wording. Inquiry
  methods now read "Returns …" on every surface, following 1.x's
  `InquiryControl` prose rather than the async facade's "Inquires …". The #570
  parity gates, the #651 paired-gate assertion, and the closed-inventory gates
  all stay in place; the ones that read facade source text now read the shared
  table instead, and each was re-verified by breaking the property it guards and
  watching it fail.
- `image().set_flip_both()` is now gated on `HasCombinedImageFlip` rather than
  `HasImageFlip` (#651). It sends the *combined* flip opcode, the same one
  `set_flip_mode` sends, so the split gate let SonyFR7, SonyBRCH900 and
  SonyEVIH100 — which declare `ImageFlip` but not `CombinedImageFlip` — send
  that opcode's `Both` while having no way to send its `Off`. 1.x reached the
  combined opcode only through `set_image_flip(mode)`, gated on
  `HasCombinedImageFlip`; those three profiles could not send it at all. A new
  ledger assertion pins both halves of a toggle to one capability gate so the
  split cannot reappear. Callers on a profile that only declares `ImageFlip`
  should use `enable_flip()` / `enable_horizontal_flip()` and their disable
  twins, which move the axes the profile actually documents.
- Strengthened the weak and vacuous tests the second review round itemized
  (#641). Each one asserted something that could not fail: a retry counter
  compared against a count derived from the same event stream, so removing
  retries engine-wide left it green; a motion-sync helper covered by rebuilding
  the command it constructs rather than by calling it; `std::ptr::eq` between an
  accessor and its own definition; a `7 == 7` on a struct the test had just
  built; a preset terminator check wrapped in an `if let Ok(..)` that skipped
  itself silently; `StateKey::ALL.len() == 15` on a `#[non_exhaustive]` enum,
  which could not see a variant missing from the list; an
  `x.len() == x.len()`; a "type-state prevents this" claim that existed only as
  a commented-out line; an "other triggers are not capped" test that handed the
  answer to a pure function instead of checking what the engine selects; a
  shared-handle test with no assertions at all; retry-budget tests with only the
  succeeding side; a source scan satisfied by a comment; and fifteen bare
  per-trait method counts that could not see a delete-one-add-one rename. Each
  replacement was verified by breaking the code under test and watching it fail.
  Coverage was added where it was simply absent: decode-side tests for the five
  typed `StateCache` getters that had none (`focus_lock`, `digital_zoom`,
  `tally_mode`, `tally_brightness_is_high`, `variable_speed_mode`), a
  pan/tilt-limit probe away from the `0,0` fixed point where a swapped axis is
  visible, a normalized-zoom midpoint that tells the two zoom domains apart, and
  the failing side of both retry budgets. The `_op` forbidden-token gate now
  matches method declarations rather than the character sequence, which would
  have false-positived on any innocent `*_optical_*` identifier. The six async
  transport-fault and retry scenarios that ran inside one `#[tokio::test]` each
  are now one libtest case per scenario per runtime, so an early panic no longer
  hides every scenario after it. No gate was relaxed.
- Every compile-fail fixture now declares the diagnostic it expects, and the
  fixtures pinning 1.x names that no longer exist are retired (#640). The
  harness in `tests/common/compile_fail.rs` accepted any of nine error codes or
  four loose substrings, so the 39 of 45 `fail/` fixtures without a declared
  compile contract passed on any of them: a fixture importing a wholly bogus
  path was demonstrably green, because the `E0432` from the rotted path
  satisfied the same list a genuine `E0603` privacy contract satisfied.
  A fixture now states its own expectation in its source — `//~ E0603`,
  `` //~ "module `camera_id` is private" `` — and the harness matches the
  declared codes against rustc's *exactly*: a declared code rustc does not
  report fails, and so does a code rustc reports that the fixture does not
  declare. A fixture declaring an absence code (`E0432`, `E0433`, `E0599`, and
  the rest of the "cannot find" family — the codes a typo produces just as
  readily as a real removal) must also pin the message naming the path that has
  to be missing, and a fixture declaring nothing at all is rejected before it is
  compiled. Ten fixtures were pinning modules 2.0 does not have
  (`camera::accessors`, `camera::builder`, `camera::controls`,
  `camera::convenience`, `camera::inflight`, `camera::session`, `camera_impl`,
  `cache`, `constants`, `runtime::core`/`runtime::driver`): they failed with
  "cannot find", not "is private", so they pinned nothing at all. Five are
  rewritten against modules 2.0 really does keep internal (`camera::movement`,
  `camera::construction`, `async_nouns`, `async_session`, and
  `runtime::engine`/`runtime::owner`), five are deleted, and new fixtures pin
  `blocking::blocking_nouns`, the blocking transport module, and the private
  modules behind the root re-exports. `cache_module_is_internal` is gone
  outright: the module it guarded was renamed `state_cache` and is deliberately
  public. Four fixtures were failing for the wrong reason and are fixed: both
  `ignored_operation_handle` fixtures submitted a wire-value enum rather than a
  typed request, so they were rejected by `submit`'s `OperationCommand` bound
  and never reached the `#[must_use]` lint they exist to pin;
  `unsupported_optional_support_markers` named two profiles it never imported,
  so six of its twenty-one capability-bound assertions were unresolved-name
  errors instead; and `protocol_lift_helpers_are_internal` named a helper path
  that does not exist, reporting an unresolved value beside the privacy error it
  is about. `tests/camera_first_contract/`, a directory no test binary
  referenced and which therefore never ran, is gone; its one live contract moved
  into the blocking fail set. The #568 single-camera bind fixtures now declare
  `E0308` and document where the compile-time bind ends: `CameraSession::session()`
  hands back the profile-generic `Session`, whose `camera::<P>()` is
  runtime-checked by design and *does* compile with a second profile. Test-only;
  no public API change.
- `ProtocolEngine::assert_invariants` now runs from the engine itself (#636). It
  had no production call site at all — every derived index was audited only
  where a test happened to remember to ask — so a corruption on an uncovered
  path could ship. A `debug_assert!` hook now closes every mutation entry point
  over the full audit, which means it runs after every single input in a debug
  build and in the whole test suite, and compiles out of a release build.
- The invariant fuzzers now cover every session shape the engine can be
  configured into (#636): raw and Sony framing across datagram and stream
  transports, socketless ACK/completion/error frames, `Input::ReceiveFault` in
  several error shapes, network-change frames, and both Sony sequence widths.
  Each run also asserts it actually reached acknowledgement, completion, reply,
  retry and cancellation, so the generators cannot decay into a stream of inert
  frames while still passing.
- Removed the blanket `#![allow(dead_code)]` module attributes that were hiding
  roughly two hundred unused crate-private items behind stale "phase N will
  connect this" comments (#636). Genuinely dead code is deleted — an entire
  uncalled semantic-mapping layer, a superseded scheduler helper, a dead owner
  policy wrapper chain and several compatibility aliases; everything that
  survives carries a targeted `#[allow(dead_code)]` naming the consumer it is
  waiting for. The one remaining exemption is conditional on no facade feature
  being selected, where the engine and owner are unreferenced by construction.
- Documented the receive and send error contract on `AsyncTransport` and
  `BlockingTransport` (#637). The traits previously documented only EOF, while
  the value a transport's `recv_into` returns decides whether the session
  survives and whether every in-flight command is retransmitted. Both traits now
  state exactly what `Ok(0)`, an idle timeout, a session-fatal error and a
  transient fault each mean, and what the runtime does with them. On the send
  side, a datagram send failure that reported a session-fatal error value (a
  custom transport returning `Error::ConnectionClosed`) used to hand the caller
  a per-request failure that claimed a replacement session was required, while
  the session kept running; it is now normalized to a per-request
  `Error::TransportError` preserving the original cause, and the receive side
  stays the authority on session death.
- **Every normative issue-542 trace fixture is now replayed through the
  production engine and owner** (#634). Four lifecycle fixtures — observer late
  delivery, deadline classes, capacity and failures, and PTZOptics
  cancellation — previously had no production replay at all, and the two that
  did were weak: the engine replay rebuilt its expected reply route, reply
  payload and camera error code from the fixture's *input* columns, so an
  engine that corrupted every inquiry reply or collapsed every camera error
  code onto one still passed; the owner replay consumed 17 of 70 records and
  ignored the expectation columns entirely. All five lifecycle fixtures now
  replay record for record against the real `OwnerState` — the real protocol
  engine, admission permit pool, terminal observers and applied-state
  subscribers — and the protocol replay reads its reply route, payload bytes,
  attributed socket and error code out of the engine's own effects. The
  1,357-line hand-written simulator the fixtures used to be checked against is
  deleted; only the fixture-integrity checks a production replay cannot make
  (versioned trace format, scoped scenario coverage, one recognized normative
  #542 clause per expectation) survive, in
  `tests/issue_542_trace_fixture_contract.rs`. The blocking out-of-order
  fixture's first ACK block was corrected: it asserted that a raw VISCA ACK —
  which carries no request identity — could be attributed to the *second* of
  two outstanding commands. The fixture now exercises the one-candidate raw
  pre-ACK gate; the ACK's socket establishes target/socket ownership and
  out-of-order settlement is expressed at completion, while Sony sequence
  correlation remains explicit. No library behavior changed.
- **Pinned the movement wire encodings to golden byte vectors, and closed two
  validation gaps the suite could not see** (#633). Transposing the pan and
  tilt fields of the absolute pan/tilt encoder, or swapping two rows of the
  direction table, previously passed the entire test suite: the directional
  coverage compared a helper frame against an explicit frame that routed
  through the same table, and the only fixtures naming the bytes outright had
  been orphaned out of the build. Every pan/tilt direction, the absolute and
  relative position frames, and the zoom, focus, preset, and power encodings
  now have absolute byte-vector assertions that no encoder recomputes. The
  raw frame-size bound gets a fixture that is otherwise valid — legal address
  byte, legal terminator — so deleting the `raw::MAX_BYTES` branch fails a
  test instead of being covered by the terminator rule, and
  `raw::validate_axes` is now exercised through every public axis-carrying
  constructor.
- **Made empty `AffectedAxes` values unrepresentable** (#633). The public type
  now stores a `NonZeroU8`; `from_bits(0)` and deserializing zero fail, there is
  no `NONE` sentinel, and intersection returns `Option<AffectedAxes>` because
  disjoint sets have no valid result. Safe constructors, constants, unions,
  and downstream `OperationCommand::affected_axes()` implementations therefore
  carry the promised non-empty guarantee without a second preparation-time
  validation branch. The niche keeps `AffectedAxes` and
  `Option<AffectedAxes>` compact while preventing a targeted operation from
  vacuously reporting settled without observing any axis.
- **Packaging and release-machinery polish** (#642). `grafton-visca-macros`
  now ships `LICENSE-MIT` and `LICENSE-APACHE` in its published tarball: it
  declares `MIT OR Apache-2.0` and both licences require their text to
  accompany the distribution, and its README linked two files the package did
  not contain. `deny.toml` is excluded from the published main crate — it is
  CI-only configuration, in the same class as the already-excluded `api/`
  baselines — and the `exclude` list now states why `CHANGELOG.md` and
  `CONTRIBUTING.md` are deliberately kept. All third-party workflow actions are
  pinned to immutable commits, including `actions/checkout`; the publication
  workflow also pins its toolchain, and refuses to publish
  unless the remote tag object still matches the validated annotated object and
  the latest exact-head `ci.yml` workflow run is completed successfully,
  replacing RELEASING.md's honour-system instruction with gates. CI gains an
  advisory job that runs the release validator against the real repository
  with the intended next tag, so manifest and version drift surfaces on the
  pull request that introduces it rather than at publish time. The fuzz target
  gains a committed seed corpus of well-formed and malformed frames, so each
  bounded run starts warm and a crash can be pinned as a permanent regression
  seed. Two orphaned `.github/scripts` setup scripts that referenced a v0.x
  milestone and a nonexistent issue template — and that would have created
  real GitHub issues if run — are deleted. Documentation fixes: the retry
  budgets in `docs/observability_and_recovery.md` are now stated as retries
  rather than attempts and carry the missing `Movement`/`Preset` row, the
  busy-timeout term in the wall-clock budget and the backoff ceiling, the
  half-open jitter band, and the built-in-inquiry `0x02` retry path; the
  Windows CI job says that its serial tests drive a mock and that the Win32
  backend is compiled but never executed; and CONTRIBUTING's nightly install
  one-liner names the `rustfmt` and `miri` components that `--profile minimal`
  omits. The Miri script now invokes the pinned nightly explicitly as well, so
  a developer's default toolchain or directory override cannot silently select
  a stable toolchain without the Miri component.
- **Replaced the fake terminator tests with real encode-path coverage** (#627).
  `tests/no_hardcoded_terminator_test.rs` had regressed to its pre-#586
  revision: one test asserted that a `const` it declared itself equalled `0xFF`
  and never touched the crate, another only `println!`ed and could not fail,
  and the surviving source scanner matched uppercase `0xFF` only — structurally
  blind to the lowercase literals in `src/` — while exempting any line
  containing `// `. The file now drives the production encode path
  (`Request::write_into`) for real typed commands across the power, pan/tilt,
  zoom, focus, iris, preset and system families, for built-in inquiries, for
  raw-frame admission, and for both transport envelopes, asserting that every
  frame ends with the exported `VISCA_TERMINATOR` and carries it exactly once.
  Because the frames are compared against the imported constant rather than a
  literal, the constant and the encoders can no longer drift apart. The scanner
  and `tests/terminator_validation_test.rs` (three file-existence and
  string-presence assertions) are deleted: a text scan cannot tell a hardcoded
  terminator from the legitimate `0xff` in response fixtures, simulator
  scripts, framer comparisons, error codes and the constant's own definition,
  so it can only be noisy or vacuous.
- **Single-camera constructors return a camera, with the profile bound at
  compile time** (#568). Every other entry point returns a `Session`, so a
  one-camera program had to name its profile a second time through
  `session.camera::<P>()?` — and that second naming was a runtime check, so
  opening with `PtzOpticsG2` and asking for `PtzOpticsG3` compiled and failed
  on the device. `Connect::open_tcp_camera::<P>` / `open_udp_camera::<P>` (and
  the blocking equivalents) now return a `CameraSession<P>` that owns its
  session and hands out the `P` camera view with no turbofish and no fallible
  projection; a mismatch is not expressible, as in 1.x. The configured forms
  are `CameraConfig::<P>::open_camera` / `open_camera_async`, and
  `CameraSession::open` takes a caller-owned transport with the same bind.
  `close` mirrors `Session::close`, and dropping the value tears the session
  down. The multi-camera `Session`/`camera_for` path is unchanged.
- Sized the retry budget against the request's own deadline (#566). It was two
  seconds, shorter than every profile's completion deadline, so re-enabling
  completion retries alone would have changed nothing. The default budget is
  now the largest of 1.x's ten seconds, twice the request's governing deadline,
  and the profile's busy timeout. This leaves room for at least one further
  full-length attempt whenever retry policy and correlation evidence permit it.
- Restored the ACK backoff exponent cap and added deterministic backoff jitter
  (#566). 1.x capped the ACK backoff exponent at five — 32x the initial delay —
  and left completion, inquiry, protocol-error and transport-fault retries
  uncapped; that distinction is back. **1.x had no jitter at all**, so the
  jitter here is new rather than restored: the rewrite's `maximum_backoff`
  ceiling makes concurrent retries converge on the same instant and stay there,
  which is the collision a backoff exists to break up. Each wait is now drawn
  from the half-open equal-jitter band `[ceiling / 2, ceiling)`, so no request waits
  longer than 1.x would have. The draw is a pure function of the engine's seed,
  the request identity and the attempt number — never of wall-clock time or
  process entropy — so the engine remains a total function of its inputs and
  the exact sequence is pinned by test.
- Documented the stream write-failure policy explicitly (#565). A failed
  datagram write fails exactly one request, with its own transport error, and
  the session keeps running. A failed stream write poisons the session on
  purpose: no transport trait in this crate reports how many bytes of a frame
  reached the wire, so a partial write must be assumed and the byte-stream
  position treated as unknowable. `Error::StreamPoisoned` carries the exact
  transport cause in its reason and is the one terminal error that answers
  `Error::requires_new_session()` correctly (#564). 1.x drew the same line.
- Gated the async noun surface and added a cross-surface parity test (#570).
  Only `blocking_nouns` carried a per-row ledger gate, so deleting or
  misclassifying an async noun method failed no test: the published API
  snapshots diff each facade only against its own baseline and never against
  each other. `async_nouns` now carries the same gate against the closed
  `command::surface` ledger, and a new crate-private parity test reads all
  three noun facades — async, blocking, and the dynamic projection — and
  asserts they agree method for method on name, semantic return class, and
  capability bound, all derived from the ledger rather than from a
  hand-maintained expected table. That gate found eleven exposure rows
  (`brightness_*` and `compensation_*`) recorded in the ledger with only the
  noun's own marker while all three facades gate them on
  `HasBrightnessControl` / `HasExposureCompensation`; the ledger now records
  those typed markers. The semantic facade comparison and command
  classifications are derived from `BuiltinCommand::ALL`, the generated
  inquiry table, and the noun ledger. Closed-universe cardinalities remain
  intentionally literal review sentinels: the compiled test exposes 149
  commands (146 target-facing and three protocol exceptions), 62 inquiries,
  14 nouns, and 217 noun-table rows, while the integration gate mirrors the
  published constants. Assertions that depended only on another file's
  rustfmt-sensitive layout were removed. Test-only: the public API is
  unchanged. This #731 audit corrects the earlier draft's inaccurate claim
  that every cardinality was derived.
- Operation-handle drop semantics match 1.x exactly: drop is `detach` and
  never stops hardware (#567). Dropping a handle relinquishes the observer and
  nothing else, so an early `?`, a panic unwinding past it, or a forgotten
  binding leaves physical movement running until an explicit stop ends it.
  This is documented rather than changed — 1.x behaved identically — so it is
  not a migration item, and the migration-table row that implied otherwise is
  corrected. Callers who want motion bounded by a scope write a stop-on-exit
  guard; the pattern is documented in `docs/migration_2_0.md` and demonstrated
  in `examples/operation_handles.rs` (and in its async wrapper form in
  `examples/operation_handles_async.rs`). No new public API.
- Standardized endpoint defaults, transport configuration, preflight
  validation, cancellation, retry, and observability behavior across the
  supported runtime and transport combinations.
- Pinned every CI toolchain to an exact version (stable 1.98.0, nightly
  2026-08-26, MSRV 1.88.0) so the byte-compared gates stop breaking on
  unrelated pull requests whenever rustc releases, kept the declaration-based
  compile-contract harness on that pinned toolchain, regenerated the
  `api/2.0.0-rc.1` public API snapshots against it, and installed the nightly
  explicitly in the snapshot job so `cargo public-api` can build rustdoc JSON
  instead of failing on a missing `nightly` toolchain (#562).
- Stopped shipping the public API snapshots to crates.io and shrank them
  (#572). `api/` was 71% of the published tarball — 1.8 MiB of CI baseline text
  with no use to consumers — and is now in the `exclude` list, taking the
  package from 355 files / 2.5 MiB compressed to 347 files / 737 KiB. The seven
  byte-compared surfaces are reduced to three (`blocking`, `tokio-dyn`,
  `all-features`), which measurably cover the same items: `blocking` is a
  strict superset of the retired no-default surface, `tokio-dyn` of the retired
  async surface, and `all-features` of the rest. `--simplified` drops the
  compiler-emitted blanket impls that were ~42% of every file and identical for
  every public type; auto-trait and auto-derived impls are still tracked. The
  snapshots and their regeneration procedure are now documented in
  `CONTRIBUTING.md`, which also drops its stale instruction not to tag without
  "both semver surfaces" — a gate that no longer exists.

### Removed

- **Removed the public no-op send-buffer configuration** (#736).
  `BufferConfig::send_buffer_size` and
  `NetTransportBuilder::send_buffer_size` never influenced a production
  transport or owner: wire encoders already reuse fixed protocol-bounded
  buffers, and the setting was read only by a test-only allocator. Receive and
  framing limits remain configurable through `recv_buffer_size` and
  `max_buffer_size`.

- **Removed the duplicate standard-connection builders and constructor
  aliases** (#729). `ConnectBuilder`, `TcpConnectBuilder`,
  `UdpConnectBuilder`, and `SerialConnectBuilder` duplicated the configurable
  `CameraConfig<P>` surface. `open_tcp_camera`, `open_udp_camera`,
  `open_camera`, and `open_camera_async` became redundant when their canonical
  unsuffixed forms began returning `CameraSession<P>`. The serial `_camera`
  aliases added during #650 are also removed: serial is the multi-target path,
  so use `open_serial` / `open_serial_async` and `camera_for`.

- **Removed unsourced or ambiguously decoded image inquiries and value
  vocabularies** (#715). `ResolutionInquiry`, `ResolutionMode`, and
  `image().resolution()` claimed `09 04 63`, which the source-backed table
  identifies as Picture Effect. `BlackWhiteInquiry`,
  `BlackWhiteModeInquiry`, `BlackWhiteMode`, and the corresponding
  `image().black_white*` accessors used unverified `04 01` / `04 73` registers.
  There is no typed replacement for either vendor dialect; use a deliberately
  specified `raw::Inquiry` only with model/firmware evidence. Source-backed
  black-and-white state remains available as
  `image().picture_effect()` / `PictureEffectInquiry`.

- **Removed the ambiguous aggregate noise-reduction inquiry vocabulary**
  (#715): `NrLevelInquiry`, `NrModeInquiry`, `NrSpeedInquiry`,
  `NoiseReductionLevel`, `NoiseReductionMode`, `NoiseReductionSpeed`, and the
  aggregate `noise_reduction_level` / `noise_reduction_mode` accessors. Use the
  dimension-specific `noise_reduction_2d_mode()`, `noise_reduction_2d()`, and
  `noise_reduction_3d()` queries and their corresponding value types. The new
  `NoiseReduction2DModeCommand` / `NoiseReduction2DModeInquiry` pair owns the
  source-backed `04 50` register explicitly.

- **Removed the unverified named picture-effect modes** (#715):
  `PictureEffectMode::{Negative, Sepia, Sketch, Emboss, Mosaic}`. Built-in
  profiles retain the sourced `Off` and `BlackAndWhite` modes. A known
  model-specific value may be represented explicitly as `Unknown(raw)` and
  sent on a profile with picture-effect support; 2.0 does not assign
  unsupported names to those bytes.

- **Removed nine more never-constructed public `Error` variants** (#722):
  `CommandTimeout`, `CameraBusy`, `CameraMoving`, `CameraNotReady`,
  `CommandRejected`, `PresetNotFound`, `NoResponse`, `ValidationError`, and
  `UnknownResponseKind`. Runtime and observer deadlines already report the
  reachable `Error::Timeout`; camera protocol errors use their exact VISCA
  variants, and capability validation continues to return the public
  `capabilities::ValidationError` directly. Removing `Error::ValidationError`
  also removes its unused `From<capabilities::ValidationError>` conversion.
  The Tokio error-handling example now classifies only outcomes the library can
  produce, and CI inventories every remaining `Error` variant against a
  production construction site. Because `Error` is `#[non_exhaustive]`, callers
  already require a wildcard arm; only code that explicitly constructed or
  matched one of these unreachable variants needs adjustment. Public API
  snapshots regenerated.

- **Withdrew the public `timeout` module** (audit #685; the change landed in the
  newest rc commits with no changelog note). `pub mod timeout` is now
  `pub(crate)`, removing `timeout::{TimeoutConfig, TimeoutConfigBuilder,
  TimeoutPolicy, CommandCategory, Deadline, TimeoutGuard}`, the
  `timeout::TimeoutManager` trait and its implementations, and the
  `CameraConfig::timeouts(TimeoutConfig)` builder setter from the public API.
  A profile's command-category completion deadlines are now expressed by the
  public `CommandTimeouts` value (see Added) and reconfigured through
  `OperationalTuning`; `docs/migration_2_0.md` maps `TimeoutConfig` to that
  surface.
- **Removed the public transport retry-configuration surface** (audit #685).
  `transport::{RetryConfig, BackoffStrategy, RetryAttempt}`, the
  `transport::DEFAULT_MAX_PENDING_QUEUE_DEPTH` constant, the
  `CameraConfig::retry_config(RetryConfig)` builder setter, and the
  `NetTransportBuilder` setters `retry_config`, `backoff_strategy`,
  `max_retries`, `max_retry_duration`, `retry_delay`, and
  `max_pending_queue_depth` are gone. Retry counts, backoff, and the wall-clock
  budget are owner policy derived from the request's timeout category and
  reconfigured through `OperationalTuning::{retry_limit, retry_timing}`;
  `docs/migration_2_0.md` maps the old `RetryConfig` fields to it.
- **Removed the public owner-only wire-primitive request types** (#678, #679).
  `request::builtin::{AddressSet, CommandCancel, InterfaceClear}` — Address Set,
  socket cancel, and interface clear — are no longer public: they are
  owner-coordinated lifecycle controls, not target-scoped `execute` payloads,
  and the raw escape hatch already refuses their wire shapes (see the #678/#679
  Changed entry). Public cancellation stays available through the operation
  handle, and the rest of `request::builtin` is unchanged.
- **Removed the eight-`Duration` profile-timing construction surface** (audit
  #685). The `ProfileSpecBuilder::timing(...)` form that took eight positional
  `Duration`s, the `ProfileTiming::completion_timeout` /
  `OperationalTuning::completion_timeout` accessors, and the
  `ProfileMetadata::COMPLETION_TIMEOUT` / `GenericVisca::COMPLETION_TIMEOUT`
  constants are removed in favor of the validated `ProfileTiming` value carrying
  a `CommandTimeouts` (see Added).
- **Removed `AffectedAxes::len` and `AffectedAxes::is_empty`** (audit #685).
  `len` is renamed `axis_count` (see Added) because the value counts axes, not a
  collection length, and `is_empty` is gone: `AffectedAxes` had already been made
  non-empty by construction (#633), so it could only ever have returned `false`.
- **Removed eight never-constructed public `Error` variants** (#687):
  `Error::LockPoisoned`, `Error::ChannelClosed`,
  `Error::SocketManagerUnavailable`, `Error::SocketManagerChannelClosed`,
  `Error::ResponseChannelClosed`, `Error::TransportMismatch`,
  `Error::NoTransport`, and `Error::TransportChannelClosed`. None was ever
  constructed, matched, or converted into anywhere in `src/`, `tests/`,
  `examples/`, or `fuzz/` — the only uses were the enum declaration, `kind()`,
  `requires_new_session()`, and unit tests that built them by hand. Six of them
  (`ChannelClosed`, `SocketManagerUnavailable`, `SocketManagerChannelClosed`,
  `ResponseChannelClosed`, `NoTransport`, `TransportChannelClosed`) were
  classified `requires_new_session() == true`, so the terminal session-recovery
  taxonomy advertised conditions the runtime cannot produce, and the
  `docs/migration_2_0.md` recovery table told migrating callers to match
  `NoTransport` and `TransportChannelClosed` — recovery arms that could never
  fire. `SocketManager*` was 1.x vocabulary for a component 2.0 deleted, and
  `LockPoisoned` cannot occur because every lock recovers its guard with
  `into_inner()` instead of surfacing a poison error. The reachable
  session-death variants are unchanged: `ConnectionClosed` and `StreamPoisoned`
  still report `requires_new_session() == true` (`UnsequencedCommandUnconfirmed`
  is no longer one of them — since #671 it is a per-request failure a live
  session survives and reports `false`), and an internally closed boundary
  channel still normalizes to
  `Error::RuntimeShutdown` (never `ChannelClosed`) at the point of failure.
  Because `Error` is `#[non_exhaustive]` a wildcard arm was already required;
  only callers that named a removed variant explicitly need to drop that arm.
- **Removed the 1.2.0 command-priority *vocabulary*** (#630).
  `runtime::Priority`, `Camera::set_command_priority` / `command_priority` /
  `execute_with_priority`, their `BlockingClient` mirrors, and
  `runtime::testing::Priority` are all gone. Public submission QoS now uses
  `SubmissionClass`, which exposes only the lower three dispatch lanes; the
  owner's urgent safety lane remains intrinsic request metadata and cannot be
  selected or demoted by callers. See the submission-priority entry under
  Added and the `Priority` → `SubmissionClass` mapping in
  `docs/migration_2_0.md`. `runtime::testing::Priority` has no replacement.
- **Removed `BlockingClient`** (#542). The blocking facade is owner-backed:
  `blocking::Connect`, `blocking::CameraConfig`, and
  `blocking::Session::open` build a `blocking::Session`, and
  `blocking::CameraSession<P>` is the single-camera handle. 1.2.0 had
  deprecated the blocking `CameraSession` methods and pointed callers at
  `BlockingClient`, so 2.0 inverts that advice and a caller who acted on the
  deprecation warning has the furthest to travel. `docs/migration_2_0.md`
  spells out the route.
- **Removed `CameraBuilder`** (#542). Construction is `Connect` for the
  simple cases, `CameraConfig` for configured standard transports,
  `SessionConfig` for reusable multi-target registration, and `Session::open`
  or `CameraSession::open` for a caller-owned transport. There is no separate
  builder type and no builder-only construction path.
- Removed the 1.x compatibility feature aliases.
- **Removed the `tcp` feature** (#573). It was in the default set but gated no
  code — there was never a `cfg(feature = "tcp")` anywhere in the crate — so
  enabling or omitting it built exactly the same library while implying that
  standard TCP was optional. Standard TCP and UDP are not features: they are
  built from `std` and the runtime adapters and compile with whichever facade
  is enabled. Manifests that name `tcp` explicitly (`features = ["tcp"]`, or
  `default-features = false` plus `tcp`) must drop it; nothing else changes,
  because the default feature set is now `["blocking"]` and builds the same
  code it did before. This is a feature-list change made while 2.0.0-rc.1 is
  unpublished.
- Removed dead CI machinery and restored the coverage 2.0 had silently dropped
  (#573). Deleted `.github/workflows/test-features.yml`, a `workflow_call`-only
  workflow nothing invoked, and `.github/actions/setup-sccache/`, referenced by
  no workflow. `deny.toml` is now executed by a pinned `cargo-deny` job instead
  of sitting in the tree unenforced, and `cargo audit` runs again. Added a
  Windows job (the blocking serial transport is a different `serialport`
  implementation there) and a macOS check job. The `removed-features` job,
  which re-proved against a live compiler what the manifest inventory test
  already pins, was folded into `tests/issue_548_supported_surface_inventory.rs`.
  The README feature-union table promised automated validation of
  `runtime-tokio,transport-serial`, which no matrix leg covered; that leg is
  back, and the table now names the CI job that checks each union.
- **Removed `Error::to_public_error()`** (#614). The helper was a 1.x
  carry-over with zero callers anywhere in the 2.0 tree, and its one mapping
  with a reachable input was wrong for 2.0: it folded `Error::NoSocket` into
  `Error::NoTransport`. `NoSocket` is the camera's `0x05` answer — transient
  socket-table capacity on a healthy session, classified `ErrorKind::BufferFull`
  and retryable (#501, #566) — while `NoTransport` was one of the variants
  `Error::requires_new_session()` reported as session death (itself since
  removed as never-constructed, #687), so anything that had started calling the
  helper would have turned a retry into a spurious reconnect. Its remaining arms
  mapped variants 2.0 never constructs.
  Nothing is lost: in 1.x the helper had a single call site,
  `RuntimeHandle::normalize_boundary_error`, whose preceding match arm already
  claimed the whole channel-closed family, and 2.0 normalizes a closed
  boundary channel to `Error::RuntimeShutdown` at the point of failure instead.
  Callers that want the coarse view should match on `Error::kind()`, and
  callers deciding whether to reconnect should use `requires_new_session()`.

### Fixed

- **Default command and operation observers now cover their complete retry
  budget** (#749). The shared observer rule used by inquiries now also governs
  ordinary commands and operation handles: the default wait is the larger of
  the governing completion/reply/settlement deadline and
  `retry.total_budget`. A lost ACK, `CommandBufferFull`, or a sequence-correlated
  Sony completion retry therefore
  cannot physically replay a command after the default observer returned
  `Timeout`. Explicit `*_with_timeout` calls and `detach` retain their existing
  observer-only semantics; neither cancels the engine entry nor sends STOP.

- **Aligned typed value domains with advertised profile ranges and metadata**
  (#754). `IrisLevel` now accepts the built-in `0x00..=0x1E` wire union and
  `GainLevel` the full `0x00..=0x0F` nibble domain; profile admission still
  applies each camera's narrower range. Iris/gain inquiry readback and
  completionless iris settlement can therefore accept BRC-H900/FR7 values in
  the formerly unreachable upper halves. Percentage conversions now derive
  from each typed maximum and round consistently, so 100% reaches every
  supported level. Coarse pan/tilt `Fastest` clamps to the selected profile's
  maxima, including EVI-H100 and Nearus BRC-300. BRC-H900 and EVI-H100 no
  longer advertise unsupported shared noise-reduction metadata; the profile
  validator rejects future typed-range or NR metadata/typed-support drift.

- **Unified public `ViscaInquiry` derive decoding** (#752). A derive with
  `parser = ...` now gives its inherent `parse_response()` method the exact
  same canonical `InquiryKind` decoder used by `Inquiry::decoder()`, rather
  than a separately generated parser template. The two public paths therefore
  agree on every supported parser selector, including `Digital`'s `OnIs03`
  convention (`[0x03]` means enabled) and 4- or 8-nibble zoom-position
  replies. Explicit override attributes (`Custom`/`parse_with`,
  `BoolConvention`, `data_variant`, and `value_type`) retain their established
  behavior through the same shared decoder; selectors that identify a built-in
  table shape use the response-kind table as the single authority for wire
  decoding.

- Incomplete raw stream prefixes with an invalid response source are now
  discarded as `Ignored(MalformedFrame)` at a raw-correlation release, matching
  the existing complete-frame behavior. Blocking and async owners remain
  running after `80 50 dd`, passed-through `88 30 02`, or stray noise; only a
  genuine framer overflow remains terminal (#745).

- Blocking raw-correlation tombstone waits now stop at the submitting caller's
  absolute observer deadline even while every receive attempt faults (#747).
  Deadline expiry returns `Timeout` with the session intact instead of polling
  until the permanent-fault threshold and closing the session; a genuinely
  permanent fault proven while observer budget remains still closes normally.

- **Restored raw emergency-stop reachability during cancellation and recovery**
  (#744). A pending socket cancellation now gates only ordinary first writes on
  its own camera target; an intrinsic `Urgent` stop reserves the next physical
  pacing slot instead of failing `TransportBusy` or letting the deferred cancel
  take that slot. A raw `PreAck` tombstone now releases an ACK to the sole live
  urgent candidate, so a stop admitted through lost-ACK recovery is confirmed
  instead of being falsely reported `UnsequencedCommandUnconfirmed`. Blocking
  and async owner tests pin both the safety write and ACK binding.

- A raw ACK that names a socket held only by an expired predecessor now treats
  the camera's assignment as authoritative (#750). The stale exact-socket
  quarantine is downgraded to the same unkeyed `PreAck` hold used for a
  displaced live owner, retaining its original ambiguity deadline while
  allowing the uniquely resolved successor to own, cancel, and complete on the
  camera-named socket. Blocking and Tokio owner regressions cover the matching
  live-owner and inert-hold cases.

- Blocking serial writes now report success when the final low-level write
  accepted the complete frame, even if that syscall returned after the logical
  deadline (#748). A delivered command—including an emergency stop—therefore
  cannot be misreported as `Timeout` and poison an otherwise usable stream
  session; genuinely partial writes still fail under the fixed whole-frame
  deadline.

- **Hardened both serial startup paths and command submission** (#756).
  Blocking commands and handshakes now share one whole-frame, deadline-bounded
  write loop: interrupted device writes retry, poll expiry maps to `Timeout`,
  and Address Set uses its remaining attempts after either condition. Address
  Set discards and resynchronizes after an oversized delimiter-framed noise
  burst instead of aborting connection setup. Every timeout sent to a serial
  device is rounded up to one millisecond, avoiding Windows' zero-millisecond
  no-timeout mode while preserving the owner's precise logical deadline.
  Finally, Tokio serial commands and startup handshakes no longer call
  `flush`/device drain (`tcdrain` on POSIX), which could block an async runtime
  thread indefinitely despite its configured timeout.

- **Made the public-error reachability release gate non-vacuous** (#736). The
  gate now inventories one explicit production constructor for every public
  `Error` variant instead of accepting pattern matches and documentation as
  evidence. A mutation fixture deletes the real `SyntaxError` constructor
  while retaining its engine match and proves that CI fails.

- **Corrected three Sony FR7 wire identities exposed by the #730 reference
  audit.** Push AF/MF now uses R7's distinct `7E 04 58` press/release family
  instead of colliding with `7E 01 0A` red tally; normal/extended 24/50-step
  pan/tilt speed selection now uses `06 45 08/18` instead of the unrelated
  `7E 04 1B` preset-speed selector; and ND-preset inquiry now uses
  `09 7E 01 53` instead of legacy `09 04 66` picture-flip state. The exhaustive
  wire fixture and consolidated reference pin all three corrections.

- Built-in inquiries now treat camera syntax error `0x02` as a retryable
  rejection and consume their configured retry budget before failing (#731),
  restoring the 1.x behavior. The exception is keyed by the prepared
  built-in-inquiry fact: a custom inquiry receiving the same error remains
  terminal and is never replayed implicitly.

- The terminator regression now pins both legal final-`FF` data cases from
  #683: `PresetSet(255)` emits `... 01 FF FF`, and
  `DirectMenuControl::new(00, FF)` emits `... 00 FF FF` (#727). The
  `DirectMenuControl` rejection of `FF 81..88` remains deliberate and is now
  recorded in the protocol reference: after a delimiter-valued byte, an
  address-shaped byte could be interpreted as a second addressed VISCA frame.

- Runtime profiles that retain a built-in profile's capabilities, pan/tilt
  coordinate codec, and envelope may now tune operational timing, transports,
  socket/cancellation policy, settlement axes, and inquiry availability while
  still projecting the matching compile-time camera facade (#728). Reply
  domains remain capability-owned and never depend on mutable profile identity.
  The shared `04 39` exposure-mode command and inquiry now report one
  `shared exposure-mode family` rejection on every unsupported profile. The 55
  optional typed surfaces, their private dense bits, stable serde spellings,
  public marker traits, registry marker impls, and contributor vocabulary table
  are generated from one declarative registry; the old bit-30 persistence claim
  was removed because `TypedSupportSet` serializes names and exposes no numeric
  representation. The intentional `HasExposure`/`HasImageProcessing` baseline
  asymmetry is now documented. The generated contributor-table assertion also
  normalizes checked-out CRLF line endings so the same registry-derived
  documentation passes on Windows.

- Silent open peers are now covered by the recovery contract (#719).
  `MetricsSnapshot::received_frames` provides positive liveness evidence for
  application-owned heartbeats; recovery docs and the runnable example explain
  why `Timeout` and `UnsequencedCommandUnconfirmed` do not themselves require a
  new session. Raw OS `io::ErrorKind::TimedOut` receive failures are no longer
  swallowed as idle reads, so TCP keepalive exhaustion is normalized promptly
  to terminal `ConnectionClosed`. Custom transport idle timers continue to use
  `Error::Timeout`.

- Raw stream correlation release now gives an ambiguous partial frame one
  engine-owned grace interval, bounded by the configured read timeout and 100
  ms, on both async and blocking facades (#713). A tail arriving in that window
  is processed under the old correlation scope; at expiry the orphan prefix is
  discarded and reported as malformed while the session remains usable. This
  replaces the async 64 zero-time-poll `StreamPoisoned` failure and the
  blocking-only ~64 ms poll-count behavior.

- PTZOptics G2 and G3 3D noise-reduction inquiries now decode every value in
  the public `NoiseReduction3DLevel` domain (`0..=8`), matching the values their
  typed `04 54` setter admits (#717). The archived inquiry table also records
  `0..=8`; a well-formed level `6`, `7`, or `8` is no longer rejected as an
  invalid response merely because the current portal's inquiry row lists
  `0..=5`. Blocking and async round-trip regressions cover G2, G3, and 30X.

- **Corrected the red/blue tuning and NDI-mode wire bytes in
  `docs/visca_reference.md`, and added a test that pins the reference to the
  encoders** (#688). The reference — cited in `README.md` as the evidence base
  for built-in profile decisions — documented red/blue tuning as a fabricated
  6-byte `0A 01 12`/`0A 01 13` vendor extension and NDI mode as a 5-byte
  `0B 01 01/02/03/04` frame. Both contradicted the shipped (1.x-identical)
  encoders, which emit `81 01 04 43/44 00 00 00 pq FF` for tuning and
  `81 0B 01 01 01/02/03/04 FF` for NDI mode. The rows now match the encoders, a
  new erratum records that red/blue *tuning* and *gain* share the `04 43`/`04 44`
  opcode and byte-identical inquiries (`81 09 04 43`/`44`), and
  `command::tests::visca_reference_wire_rows_match_encoders` now cross-checks a
  set of the reference's wire rows against the live encoder output so the two
  cannot silently drift apart again. Documentation only; no encoder behavior
  changed.
- **A babbling peer can no longer starve async shutdown, `close()`, admission,
  or an emergency stop** (#675). Decision D2 (#625) bounded only the *failing*
  arm of the receive/boundary livelock. The *succeeding* arm was unbounded: a
  peer that returned a valid frame on every poll won the left-biased
  `future::or(receive, boundaries)` selection forever, so the boundary sources —
  shutdown, cancellation, admission, control, timer — were never polled.
  `shutdown()` returned `Ok` (the signal entered its one-slot lane) yet the
  session was simultaneously unusable and unkillable: `close()` never returned,
  an emergency stop could not be admitted, and reads continued after shutdown.
  This was fatal on smol and on a custom `AsyncTransport`; tokio survived only by
  an accident of its cooperative budget. The async actor now keeps D2's
  progress-sensitivity but adds a **fairness ceiling**: after a run of
  consecutive receive-first wins (tied to `frames_per_receive`) it forces one
  boundary-first turn regardless of progress, restoring #625's own acceptance
  criterion that the boundary channels are always eventually polled. When no
  boundary is queued the receive still wins the forced turn, so a busy transport
  is never stalled — only guaranteed to yield the front periodically. Liveness
  tests on both tokio and smol pin that a babbling transport cannot prevent
  admission or shutdown/close, and the D2 ordering property (a buffered valid
  frame settles engine state before a simultaneously-ready control observer sees
  it) is retained.
- **A stalled async write can no longer park the actor and hang `close()`**
  (#675). `driver.write(...).await` had no timeout: a peer that accepted the
  connection but never drained (a zero receive window, serial flow control)
  parked the actor inside the write, where no boundary can preempt, so `close()`
  blocked forever. Each write is now bounded by the session's `write_timeout`; if
  it elapses the write is abandoned as a failure — a byte-stream write that can
  no longer be confirmed poisons the session, a datagram write fails only its own
  request — and the actor returns to servicing boundaries.
- **The async `read_timeout` and `write_timeout` builder knobs are now live**
  (#675); see the Changed entry below. They were inert on every async transport
  (`async_tcp`, `async_serial`, `async_udp`, `tokio/serial`) even though the
  public builder sells them as 5 s defaults — only the blocking sockets applied
  them.
- **An immediately-returning no-data async read no longer hot-spins the actor**
  (#675). A transport that reported "no data" without blocking drove the receive
  loop at hundreds of thousands of reads a second. A run of consecutive no-data
  receives is now paced by the same escalating, next-wake-clamped pause the
  transient-fault path uses, recording no fault and spending no retry budget, so
  an indefinitely idle transport is throttled without ever being mistaken for a
  broken one.
- **A quirky-but-delimited stream frame no longer poisons the session** (#672),
  restoring the 1.x log-and-continue tolerance the rewrite lost on byte streams.
  On a stream transport (TCP, and serial), a single frame the framer already
  delimited at its `FF` boundary but that the strict decoder does not classify —
  a padded ACK (`90 41 00 FF`), a vendor socket nibble (`90 43 FF`), an RS-485
  echo of the controller's own frame (`81 01 04 07 00 FF`), a late address-set
  reply (`88 30 02 FF`), a truncated frame (`90 FF`), a stray `FF` line-noise
  byte, and the other shapes the review demonstrated fatal — turned an
  `InvalidResponse` classifier verdict into a framing poison that killed the
  whole session and every in-flight request. The datagram path already discarded
  such a frame as `Ignored(MalformedFrame)`, and 1.x logged and continued in
  both runners; the classifier verdict is now decoupled from the session
  consequence, so a delimited-but-unclassifiable frame is discarded and counted
  (new `OwnerMetrics::ignored_malformed_frames`) on streams too while the session
  stays running and the command is settled by the next well-formed reply. Only a
  genuine loss of the framing position (cumulative buffer overflow, or a
  boundary-free read past `max_buffer_size`) still poisons a stream. A
  `malformed-frame-tolerance` family and a production stream replay are pinned in
  the 1.x behavioral-parity oracle.

- **More than 64 decodable frames in one stream read no longer poisons the
  session** (#674). A single read that decoded past `frames_per_receive`
  (default 64) returned `Error::ResponseTooLarge` — treated as a fatal framing
  failure — and a 256-byte receive buffer holds up to ~85 three-byte VISCA
  frames, so any burst of ≥65 replies (well within the admission window of
  outstanding ACK+completion frames) killed the session. The decode now stops at
  the frame limit and leaves the remaining complete frames buffered for the next
  receive (the framer already retains bytes across reads, bounded by
  `max_buffer_size`, which still fails loudly on a genuine overflow) instead of
  poisoning over a large-but-valid burst. The remainder is drained promptly on
  the next owner turn without waiting for more bytes. The frame-count error also
  no longer mislabels a frame *count* as a byte count.

- **A misaddressed IP camera answering with its chain address no longer poisons a
  single-target session** (#681), restoring the #590/#598 compatibility the
  rewrite dropped. A single-target IP session required the reply source to be
  exactly `0x90`, so a camera configured with VISCA address 2 answering
  `A0 41 FF` got `StreamPoisoned` (stream) or `UnsequencedCommandUnconfirmed`
  (datagram). 1.x attributed any reply to the sole outstanding command
  (camera-blind), because an IP reply carries no routable source. A single-target
  IP session now accepts any `0x9y..=0xFy` reply source and attributes it to the
  sole target; the strict `0x90` check is kept when more than one target is
  registered, where the source cannot disambiguate.
- **A blocking emergency stop reaches the wire on a raw profile even while an
  operation handle is still un-awaited** (#673). A public blocking operation
  handle must name a request whose first transport write already succeeded, and
  on a raw profile the engine keeps at most one command in its unacknowledged
  window (the single-candidate gate). Together these meant that while a caller
  held one un-awaited raw operation handle, a second operation submit — including
  `motion().stop_all_motion()` and typed `Urgent` stops (`PanTiltStop`,
  `ZoomStop`, `FocusStop`) — lost the first-dispatch race and was rejected
  `Error::TransportBusy` with **zero** bytes written while the camera kept
  moving, an unbounded window not closed by any ACK deadline. The blocking owner
  now drains that pre-ACK gate before the first write: when the gate is the sole
  obstacle and a command socket would be free once the pending ACK lands, it
  pumps the peer's ACK — bounded by the submitting request's own ACK budget — so
  the stop's first write wins and the returned handle still names a written
  request. Genuine socket-capacity contention (every command socket occupied by a
  distinct in-flight command) still fails fast with `TransportBusy`, since
  pumping an ACK there would not free a socket. The async facade already pumped
  the ACK through its always-running actor and never exhibited the stall.
- **An engine-initiated session poison is surfaced by `shutdown()`/`close()`
  instead of masked as a deliberate `RuntimeShutdown`** (#680). The owner's
  session error was set only for owner-supplied `Close`/`Poison`/`Shutdown`
  inputs and a stream write failure. An engine-initiated terminal transition — a
  deadline expiry, the strict `strict_unconfirmed_poison` opt-in, or a
  stream/framing self-poison — reaches the owner only as a payload-free
  `SessionChanged` effect, so the session error stayed unset: a subsequent
  `shutdown()`/`close()` returned `Ok(())` and then re-latched `RuntimeShutdown`
  (`requires_new_session() == false`), defeating a cleanup path or supervisor
  that keys its rebuild on that result, and the `SessionChanged` diagnostic
  `reason` collapsed to `Other`. The owner now learns the engine's actual
  terminal error on the first non-`Running` transition and latches it, so
  `shutdown()`/`close()` return the true cause (e.g. `StreamPoisoned`, which
  `requires_new_session()`), the diagnostic reason is the real `ErrorKind`
  (`IoClosed`), and the documented recovery loop rebuilds.
- **`set_tuning` on a poisoned or closed blocking session returns the session's
  terminal error instead of silently succeeding** (#690). The blocking
  `reconfigure` path mutated owner state directly and never consulted the
  boundary/terminal gate every other blocking entry point takes, so
  `Session::set_tuning` returned `Ok(())` on a poisoned or shut-down session —
  contradicting its documented contract that it "returns the session's terminal
  error if the owner is gone." It now takes the same `enter` turn a submission
  does: a live session still reconfigures, a re-entrant call is `TransportBusy`,
  and a terminated session yields its terminal error. (Together with #680 the
  poisoned-session case now surfaces the true poison rather than nothing.)
- **BREAKING: static, erased, and direct typed routes now enforce the same
  row-specific evidence gates** (#684). Broad noun gates previously admitted
  operations whose exact command rows were not established for a profile:
  - *Tally families.* Sony FR7's sourced red/green commands and inquiries remain
    behind `HasTally`. PTZOptics packed status and mode/auto-adjust rows now use
    the distinct `HasPtzOpticsTally` gate, while brightness rows use
    `HasTallyBrightness`. No built-in profile grants either candidate-extension
    gate. BRC-H900 loses `HasTally` and tally metadata because R11 does not
    establish the FR7 tally family. Unsupported static, erased, and direct
    typed calls all reject before transport I/O; confirmed vendor extensions
    remain reachable through the raw-command escape hatch.
  - *Image subcontrols.* Image-freeze control and the vendor defog-level inquiry
    no longer inherit permission from broad `HasImageProcessing`. They use
    `HasImageFreeze` and `HasDefogLevel`, respectively, and no built-in profile
    grants either surface without exact model-specific source evidence.
  - *Base-domain inquiries.* Fifteen inquiries (`power().state()`,
    `zoom().position()`, `focus().position()`/`mode()`/`range()`, the base
    `exposure()` and `image()` and `white_balance()` inquiries) carried no
    runtime capability gate, so a caller-built `ProfileSpec` with e.g.
    `has_power = false` could reach `dyn power().state()` though static `power()`
    cannot be named without `HasPower`. Each base-domain inquiry is now gated at
    runtime on its noun's base-domain capability, derived from the same
    `noun_marker!` the static accessors use. This is a no-op for the nine
    built-in profiles (all declare every base domain) and only tightens
    caller-built runtime profiles. A `noun_parity` test now asserts the erased
    and static inquiry gate sets are identical so they cannot drift again.

- **Preset number 255 and a `0xFF` direct-menu control parameter can be sent
  again** (#683). The stack builder that assembles every command terminated a
  frame by inferring, from the trailing byte, whether a VISCA terminator was
  already present — so whenever the last *data* byte was `0xFF` it mistook that
  data for the terminator and appended nothing, leaving the frame one byte
  short. `write_into` then reported fewer bytes than `encoded_size()` and the
  encoder rejected the command with an internal contract-string error, making
  `presets().set/reset/recall(255)` unsendable on `SonyFR7` (the one built-in
  profile whose `max_presets` reaches 255) and `menu().direct(_, 0xFF)`
  unsendable on every `HasDirectMenuControl` profile, across all three noun
  surfaces. The builder now tracks termination explicitly instead of sniffing
  the last byte: the flag is set only when an already-terminated
  complete-command constant is loaded through `from_prefix`, and it is cleared
  the moment any further data is appended, so an appended `0xFF` is always data
  and is always followed by the terminator. No currently-correct frame changes —
  the complete-command constants (`pan_tilt::HOME`, `zoom::STOP`, ...) that were
  the reason the last-byte inference existed are still emitted exactly once. A
  value-domain sweep over every preset number and direct-menu parameter, plus an
  end-to-end preparation check on `SonyFR7`, is pinned permanently.
- **`blocking` + `test-utils` no longer links an async executor** (#691),
  making the README's "native synchronous I/O with no async runtime/executor
  dependency" guarantee true for every blocking feature set rather than only the
  network and serial ones the gate already covered. `test-utils` unconditionally
  enabled `async-executor` and `futures-lite`, so
  `cargo tree --no-default-features --features blocking,test-utils --edges normal`
  linked `async-executor`, `async-task`, and `futures-lite` into a blocking-only
  graph — the exact dependency the blocking facade promises to avoid. Those two
  crates back only the async testkit (`DeterministicExecutor` and the async
  `ScriptedTransport`), which already compiles solely under `async`, so they now
  ride on the `async` feature and `test-utils` links neither. A blocking consumer
  that enables `test-utils` for `ScriptedBlockingTransport`, `Step`, and the
  `helpers` gets the same native synchronous graph as plain `blocking`; the async
  testkit is unchanged under `async`/`runtime-*`. The dependency-boundary gate
  (`.github/scripts/check-blocking-dependency-boundary.sh`) now also checks
  `blocking,test-utils` — the leg that fails before this change and passes after
  — resolves the graph with `--target all` so a `cfg(windows)`-only async crate
  cannot hide on the Linux CI host, asserts a known dependency is present so a
  change in `cargo tree` output can no longer make every check match nothing and
  pass green, and denies `futures-executor`, `async-std`, and
  `async-global-executor` alongside the existing names.
- **A UDP session opened through the async `TransportHandle` wrapper is governed
  by datagram rules, not stream-poison rules** (#677). `impl AsyncTransport for
  TransportHandle<R>` forwarded `send`, `recv_into`, and `addressing_mode_hint`
  but omitted `send_semantics`, so `TransportHandle::Udp(_)` silently inherited
  the trait default `SendSemantics::Stream` even though the wrapped `Udp`
  transport reports `Datagram` and the blocking `BlockingTransportHandle` twin
  forwards it correctly. A UDP session built the way `TransportHandle`'s own
  rustdoc shows — `TransportHandle::Udp(rt.connect_udp(...).await?)` — was then
  treated as a byte stream: one failed `send_to` or one malformed/truncated
  datagram poisoned the whole session (failing every in-flight command with
  `Error::StreamPoisoned`) instead of failing a single command, and partial
  bytes from one datagram were retained as the prefix of the next. The wrapper
  now forwards `send_semantics` to its inner transport, mirroring the blocking
  twin, and the `AsyncTransport`/`BlockingTransport` `send_semantics` docs now
  warn that a forwarding wrapper must forward this method or silently fall back
  to the `Stream` default. The trait keeps its `Stream` default (the safe,
  ergonomic choice for the common stream transport and for custom
  implementations); only the wrapper's missing forward was the defect. This is a
  2.0-only wrapper, so no 1.x program is affected. The public API is unchanged.

- **Superseded tally-gating correction** (#661; final contract in #684). An
  intermediate fix aligned `TallyOn`, `TallyOff`, and `TallyFlash` with the
  shared `HasTally` marker and briefly admitted the three PTZOptics profile ids.
  The final source audit separates the vendor families instead: Sony FR7 keeps
  only its sourced red/green `HasTally` surface; no built-in profile grants the
  PTZOptics mode/status/auto-adjust `HasPtzOpticsTally` surface or the
  `HasTallyBrightness` surface; and BRC-H900 loses `HasTally` because its model
  reference does not establish the FR7 rows. Confirmed firmware-specific
  extensions remain available through raw commands.
- **A refused `cancel` no longer consumes the operation handle** (#612).
  Cancelling an already-written command needs profile support for the standard
  VISCA socket-cancel command; `PtzOpticsG2` is the one built-in profile without
  it, and there the owner refuses with `Error::NotSupported` and deliberately
  leaves the original request scheduled and able to complete. `cancel` is a
  consuming terminal method, so the refusal used to destroy the caller's only
  observer for a command the engine had just promised to keep running — with
  drop being exactly `detach` and no STOP emitted, a caller could be left
  watching a moving axis with nothing to observe or retry through. `cancel` now
  consumes the handle only when it succeeds: a refusal returns the new
  `CancelRejected<H>`, which carries the handle back (`error()`,
  `has_operation()`, `into_operation()`, `into_error()`, `into_parts()`).
  `?` in a function returning `Error` is unchanged — the `From` conversion keeps
  the reason and detaches the handle. This restores the recovery 1.x's async and
  dyn surfaces had, where `InFlight::cancel(&self)` borrowed
  (`src/camera/inflight.rs:344`, documented at `:337`), and declines to
  reproduce 1.x's blocking asymmetry, where `BlockingInFlight::cancel(self)`
  consumed (`src/camera/inflight.rs:615`) and `blocking_runner.rs:413` discarded
  the retained result with it. Applies to `Operation::cancel` on the async and
  blocking facades and to `DynTargetedOperation` / `DynAppliedOperation`.
  Cancelling a still-queued command is unaffected: it succeeds locally on every
  profile and consumes the handle as before.
- **Hardened raw/envelope admission and response framing.** Raw VISCA now
  allows only one unacknowledged command per target; socket concurrency opens
  after ACK, while Sony sequence-based pipelines remain intact. A raw command
  whose successful send leaves its outcome ambiguous is never replayed: this
  includes ACK/completion/cancellation ambiguity, a receive fault while
  awaiting ACK, and active retry-budget expiry in `Sending`, `AwaitingAck`, or
  `Executing`. By default (since #671) it fails only that one command with
  `Error::UnsequencedCommandUnconfirmed` while the session survives — the
  whole-session poison is the `strict_unconfirmed_poison` opt-in; fixed ACK,
  completion, and error frames now require their exact lengths and reject
  trailing bytes. Raw errors use exact socket/inquiry evidence rather than
  command recency.
- **Kept transport progress and retry/cancel timing bounded.** Empty UDP
  datagrams are discarded without closing the session and share a single timed
  receive deadline; async UDP yields cooperatively after each discard. The
  total retry budget remains enforced through every later noncancelled phase,
  including active ACK, execution, reply, and active-budget expiry; cancellation
  quarantine is never shortened, and owner-issued cancellation uses the shared
  pacing gate for writes.
- **Closed profile and owner-control escape hatches.** Applied-only commands
  and optional built-in inquiries now enforce per-profile support before
  admission. Blocking shutdown is idempotent after `RuntimeShutdown` and
  performs no second I/O or resolution. Address/interface setup and socket
  cancellation remain owner-issued wire controls, with owner-issued
  cancellation intrinsically urgent; private request/transmission IDs do not
  recycle retired numeric values.
- **Strengthened release provenance and retry recovery.** Publication resolves
  only an immutable annotated tag whose peeled commit is `HEAD`, and an exact
  existing crates.io version must match the locally packaged `.crate` by
  SHA-256 and byte-for-byte comparison before publication or retry succeeds.
- **Hardened the deferred-ACK path during raw admission tightening** (#636).
  The unique-candidate latch for an ACK arriving before its write result (#297)
  was an intermediate hardening: it engaged only with exactly one candidate in
  `Phase::Sending` and never replaced an ACK already latched for that attempt.
  The stricter raw-VISCA gate now allows only one unacknowledged command per
  target, so that latch is subsumed for raw frames; Sony sequence-correlated
  envelopes retain their pipeline handling. An unattributable racing ACK stays
  inert instead of guessing.
- An absurd retry budget no longer inverts into *fewer* retries than the default
  (#636). `OperationalTuning::retry_timing` accepted a budget near
  `Duration::MAX`, which the engine turns into `submitted_at + budget`; that
  addition saturates back to `submitted_at`, so the deadline meant to mean "keep
  retrying essentially forever" landed in the past and the request got zero
  retries. Retry backoff ceilings and budgets are now bounded at one hour, far
  beyond any real VISCA retry window and safely inside `Instant` arithmetic.

- **The noun parity gate now catches the five divergences a review demonstrated
  it could not** (#638). `src/noun_parity.rs` compares the async, blocking and
  dynamic noun facades against the closed ledger, and five classes of
  cross-surface divergence were applied to the real sources, shown to pass every
  gate, and reverted: a non-`async` public method added to an async accessor was
  invisible because the reader keyed on the literal `pub async fn`; an
  `impl SomeExt for XxxAccessor` added public methods no inherent-impl reader
  sees; argument types, arity and receiver were not recorded at all, so an
  `f32`/`f64` divergence between two facades passed; the `where` reader returned
  on the *first* `P:` predicate, so `where P: A, P: B` silently dropped `B`; and
  capability bounds were normalized to their terminal path segment, so a
  blanket-implemented `shadow::HasDirectZoom` erased a capability gate. All five
  now fail. The reader was also rewritten from column-exact needles to a
  brace/paren-depth scanner over comment- and literal-stripped source, so legal
  reformatting — a one-liner `accessor!` invocation, an attribute inside one, an
  indented `impl` — no longer derails it with bogus errors, and anything the
  scanner cannot read (a macro invocation inside an accessor impl, for instance)
  is a hard failure rather than a silent skip. The dynamic facade carries no
  compile-time bounds by construction; the gate now says so where it is defined
  instead of comparing an empty set. Test-only; no public API change.
- **Removed no-op and self-satisfying assertions from the inventory gates**
  (#638). Several gates asserted things that could not fail: the class totals in
  `src/command/surface.rs` were summed back to the ledger size across an
  exhaustive match, and the noun count was added to its own complement. They are
  replaced by a pinned class distribution and a derived check that no noun
  method may reuse a reserved broadcast or cancellation spelling. The surface
  files name their own accessors as string literals inside their in-file test
  modules, so every positive `contains` gate now reads the declaration region
  only; the `BuiltinCommand::ALL` row count is anchored on the `impl
  BuiltinCommand` block instead of depending on being the last such slice in the
  file; the dynamic inquiry-method count is checked against the generated
  accessor table in `src/command/inquiry_structs.rs` rather than against the
  file declaring it; and the dead `EXPECTED_CONTROL_TRAITS` table and
  `macro_and_struct_names` helper are gone.
- Corrected the shipped documentation against the real 2.0 API (#639). The
  docs.rs front page carried 1.x shapes: `TimeoutConfig` and `MotionQuery`
  imported from the crate root, `is_moving(query)` on a method that takes no
  argument, `NdFilterMode::Clear`, `FocusLock` at the root, a noun accessor
  called on a `Session`, and a `BlockingTransport` sketch whose
  `recv() -> Bytes` the trait never had. Every one of the sixteen `ignore`
  fences in `src/lib.rs` is now a compiled doctest, feature-gated per block
  the way the README gate already is, so the front page cannot drift again.
  `docs/migration_2_0.md` is compiled the same way, which is what pins the
  canonical stop-on-exit guard to the API. Wrong claims fixed: the
  heterogeneous-envelope sentence in `docs/architecture_2_0.md` (envelope
  mismatches are always rejected; what is accepted is heterogeneous profiles
  over one raw-VISCA envelope on a serial-addressed transport, built-in serial
  included), the memory-bounds table in
  `docs/observability_and_recovery.md` (two of its eleven rows are sized from
  the transport's `BufferConfig`, so the receive row was never 4096), four
  `cargo test --test` targets in `docs/camera_profile_support.md` that exist
  only on the 1.x line, and 1.x module paths and test names cited as release
  gates in `docs/allocation_and_validation.md` and
  `docs/architecture_inventory.md`. The async stop-on-exit wrapper no longer
  claims to cover what a synchronous `Drop` guard covers: it runs on the
  body's `Ok` and `Err` returns, not on a panic or a dropped future.
  `examples/quickstart.rs` and `examples/concurrent_control.rs` no longer leak
  motion on an early `?`. Two migration gaps are filled — the `BlockingClient`
  inversion, and `AffectedAxes::ALL` growing from three axes to five, which
  makes a mechanical port fail with `Error::FeatureNotSupported` on eight of
  the nine built-in profiles. This 2.0 section is now organized in the
  Keep a Changelog subsections the file's own header promises.
- Put `docs/usage_2_0.md` under the same compile gate as the README (#613).
  The primary usage and construction guide fenced all five of its Rust
  snippets `rust,ignore`, so the page most likely to be copied verbatim was
  the one page nothing compiled — exactly the hole #563 came out of. A third
  `cfg(doctest)` `include_str!` module in `src/lib.rs` now compiles the guide
  under `cargo test --doc`, with the same per-block `#[cfg(feature = "...")]`
  rule the README and migration guide use: the Tokio, caller-owned-executor,
  and dynamic-view snippets carry `runtime-tokio`, `async`, and `dyn-api`
  respectively. Compiling them exposed two things the guide had wrong: the
  caller-owned `Session::open` snippet named an executor no bound tied to
  `Executor`, and the `SessionConfig` snippet tuned `inquiry_spacing` down to
  50 ms on a `PtzOpticsG2` target whose profile floor is 150 ms — a value the
  same page's own "tuning cannot weaken a profile's minimum pacing" rule
  rejects at run time. No snippet on the page is exempt from the gate.
- **Fixed a livelock that made an async session unkillable when a transport
  failed every read** (#625). The actor's readiness race is left-biased towards
  the transport by design, so a read that failed *immediately* — a disconnected
  USB-serial adapter surfacing `EIO`/`ENXIO`, for example — kept the receive
  branch permanently ready and shutdown, cancellation, admission and control
  were never polled at all. `submit` never returned, `shutdown` only queued a
  message nobody read, and the actor kept reading hundreds of times a second
  with no way to stop it. Four things changed. Source arbitration now keeps
  valid non-empty protocol frames strictly receive-first, but a receive that
  makes no progress (idle/no-data, a partial frame, a transient fault, or a
  discarded malformed datagram) gives ordered boundary-first polling
  (shutdown, cancellation, admission, control, timer) the next turn. This
  removes the old arbitrary eight-receive history rule, retains the required
  frame-before-observer ordering, and prevents an always-idle or always-failing
  transport from starving control. An idle read timeout
  (`Error::Timeout`, or `Io` carrying `TimedOut`/`WouldBlock`/`Interrupted`) is
  now classified as *no data* rather than as a fault, so a custom transport with
  an internal read timeout no longer burns every in-flight command's retry
  budget in milliseconds. The pause after a transient fault is clamped to the
  next scheduler wake, exactly as the blocking owner clamps to its caller's
  deadline, so a fault can no longer delay a due deadline by the length of the
  pause. And consecutive faults now escalate: the pause grows from 10 ms to a
  250 ms ceiling, and a read that has failed twelve times in a row over at least
  a second is no longer treated as transient — the session ends with the
  underlying transport error instead of retrying against a dead adapter forever.
  A successful read, or a gap of five seconds between faults, clears the run.
- **Fixed a boundary request racing actor teardown hanging its caller forever**
  (#626). The actor answered every queued admission, cancellation and control
  message as it exited and then dropped its receivers, but a message that landed
  in between was stranded: the handle's own sender keeps flume's queue alive,
  and with it the reply sender inside the stranded message, so the caller's wait
  never disconnected. This hit exactly the caller who had just watched the
  session die from its own operation and immediately asked a follow-up question
  — `metrics`, `snapshot`, `subscribe_applied`, `subscribe_diagnostics`,
  `cancel` or `submit`. Every boundary wait is now raced against a liveness lane
  that disconnects after the actor finishes its boundary drain and drops its
  driver, and re-checks the reply once it does, so a message the drain *did*
  answer still returns its real answer while a stranded one returns the
  session's terminal error promptly. The drain itself now loops until one whole
  pass finds every lane empty.
- **The async owner no longer kills the session over one malformed datagram**
  (#637). A single undecodable datagram — a stray `01 41 ff` carrying a
  controller source byte no camera ever sends — terminated the whole async
  session, while the blocking owner had always failed it per request and kept
  pumping. A datagram that does not decode is one bad datagram: nothing else was
  consumed and the next one frames independently, so it is now discarded and
  recorded as an ignored malformed frame. The byte-stream verdict is unchanged,
  because there a decode failure means the stream position is unknowable.
- **Restored the 1.x retry coverage the rewrite narrowed** (#566). Lost-ACK and
  post-ACK completion-timeout replay now applies only to sequence-correlated
  Sony traffic, where the same sequence permits recovery; raw timeout replay
  after a successful send is intentionally superseded by
  `Error::UnsequencedCommandUnconfirmed`. Conclusive camera rejections remain
  retryable. In that sequence-correlated path, a lost ACK retries for every
  retry class except `Never`, instead of only `Standard`, which had left all 32
  movement requests and every preset dying on a single dropped ACK frame.
  Per-category retry budgets are back in 1.x's shape — quick and inquiry work
  gets two attempts more than the base, network work one fewer, and a
  long-running command exactly one — replacing three flat numbers keyed on the
  retry class. `OperationalTuning::retry_limit` overrides that *base*, which is
  the knob 1.x exposed, so a request's effective count is derived from its
  timeout category rather than taken literally.
- **Restored the 1.x transport fault tolerance the rewrite dropped** (#565).
  A transient receive failure no longer destroys the session for
  sequence-correlated Sony traffic: the owner classifies the read error, and a
  transient one — the classic case is a UDP `recv` reporting ECONNREFUSED after
  an ICMP port-unreachable — retries Sony commands still awaiting their ACK
  under their bounded policy and keeps the session running. A raw command
  awaiting ACK has no sequence evidence, so the same fault poisons the session
  with `Error::UnsequencedCommandUnconfirmed` rather than replaying a possibly
  executed action. Inquiries are not retried on this path. Only a read that
  proves the connection is gone still ends the session, and it now ends it as a
  close rather than a byte-stream poison, because a failed read consumes
  nothing and cannot desynchronize framing.
- Socketless VISCA ACKs and completions work again (#565). A camera answering
  `90 40 FF` / `90 50 FF` carries no socket nibble; the transport adapter turned
  that into a hard `Error::InvalidResponse` that killed the whole session. The
  socket is now optional all the way to the scheduler, which assigns the first
  free command socket to a socketless ACK — 1.x behavior — and attributes a
  socketless completion by envelope sequence, or by sole socket ownership on
  raw VISCA. Genuinely malformed frames are still rejected.
- Named ACK sockets are exact (#565). If a camera names a command socket
  another request already holds, the ACK stays inert with `SocketConflict`
  rather than being remapped to the target's other free socket. Only a
  socketless ACK may select the first free registered socket.
- Closed the #297 ACK race at the engine level (#565). An ACK that reaches the
  engine before the write result for the frame it answers is now latched on
  that request and applied the instant the write is confirmed, instead of being
  dropped. The defense no longer depends on owner call ordering, so a future
  concurrent reader and writer cannot silently reopen the race.
- A blocking pump that ends the session now reports the session's boundary
  error, not the raw transport cause (#629). A fatal read closed the session
  and then returned the underlying `Error::Io` to whoever was pumping. `Io`
  classifies as survivable, so a caller driving an auto-reconnect loop off
  `Error::requires_new_session()` was told to keep using a session the owner
  had already closed, and only learned the truth from the *next* call. The
  observation paths that wait on a receipt hid this — a closed session fails
  the request they are waiting on, and that terminal outcome carries the right
  error — but the paths with no receipt to consult did not: settlement polling
  between two position samples, above all. The verdict is now translated once,
  where every pump caller shares it, so a settlement wait, a cancellation
  observation, or any future pump caller sees `ConnectionClosed` (or
  `StreamPoisoned` for a framing failure on a stream), with the transport cause
  preserved in the reason. The async owner already reported boundary errors
  this way.
- Ported the README and `prelude` quick starts to the 2.0 API and made them
  compile (#563). The README used the async-only `camera::Connect` path and
  called noun accessors and `submit` on `Session`; it now uses
  `blocking::Connect`, selects a typed view with `session.camera::<P>()`, and
  submits `request::builtin` commands. The `prelude` snippets now observe the
  `#[must_use]` operation handles with `applied()`/`settled()`, and the stale
  claim that `UnitInterval` carries normalized control values is corrected to
  the inquiry-conversion helpers that actually use it. A `cfg(doctest)`
  `include_str!` gate in `src/lib.rs` compiles every README snippet under
  `cargo test --doc`, so the front page can no longer drift from the API.
- Clarified blocking submission behavior around a lost dispatch race (#561).
  Public blocking operation handles now require their own initial transport
  write to succeed: when all eligible command sockets are occupied, the
  newly admitted request is terminalized as `Error::TransportBusy` and no
  handle escapes. Ordinary blocking commands, inquiries, and owner-internal
  requests retain bounded queueing; async operation submissions remain
  queue-allowed as before. `SessionConfig::admission_capacity` still bounds
  that queue and reports `Error::RuntimeQueueFull` when genuinely exhausted.
- Fixed the async owner terminating a session when a byte-stream read carried
  bytes without finishing a VISCA frame (#560). The actor treated the resulting
  empty decoded batch as end of stream and failed every in-flight request, so a
  reply split across two TCP or serial reads — routine on stream transports —
  closed the session. Only a zero-length transport read now signals a close; a
  short read that only advances a partial frame keeps the owner pumping, which
  matches the blocking owner.
- Closed the release version-gate bypasses in
  `.github/scripts/validate-release.sh` (#632). The hardware-evidence
  requirement keyed off a literal `2.x.y` match, so `v2.0.0+meta` — identical in
  semver precedence to `v2.0.0` — and every later major (`v3.0.0`, `v12.0.0`)
  published a stable release with an all-`Pending` hardware checklist. Tags
  carrying build metadata are now refused outright, and the evidence gate
  applies to every stable release with major version 2 or higher while
  pre-releases keep their candidate exemption. The checklist parser no longer
  loses the `Status` column to Markdown emphasis or letter case, rejects a
  checklist with no `Status` rows instead of passing it by omission, and treats
  `pending`/`TBD`/`TODO` sign-off records as placeholders. The tag shape check
  also rejects leading zeroes. `test-validate-release.sh` gains fixtures for
  both bypasses, later-major stable and pre-release controls, and the adjacent
  checklist and tag-shape holes.

## [1.2.0] - 2026-09-02

### Added

- `runtime::Priority` is public again in every build configuration, and all four
  documented levels (`Low`, `Normal`, `High`, `Critical`) now exist in production
  builds (#578). `High` and `Critical` were previously compile-gated behind
  `all(feature = "mode-async", feature = "test-utils")` or `cfg(test)`, so a
  released build exposed only `Low` and `Normal` while the type documented an
  emergency/safety lane. The scheduler orders queued work by `Ord` alone, so the
  upper two levels need no new scheduling code. `runtime::testing::Priority`
  keeps working and is now available in blocking `test-utils` builds too.
- Cameras can now submit at a chosen `runtime::Priority` (#589). `Camera` gained
  `set_command_priority` / `command_priority` (mirrored on `BlockingClient`),
  which set the priority every command from that handle is queued at, and
  `execute_with_priority`, which raises a single command without changing the
  handle default — the form an emergency stop needs on a camera shared behind an
  `Arc`. Previously every camera call site submitted at `Normal` and the blocking
  runner hard-coded `Normal`, so `High` and `Critical` were unreachable from the
  public API. The default is unchanged (`Normal`), inquiries keep the scheduler's
  own polling priority, and priority only decides which **queued** command is
  dispatched next: it never interrupts or reorders a command already sent.
- The async `Camera` now implements `Clone` (#597). The type-level docs, the
  connection-pooling example in the `runtime` module, and the per-handle caveats
  added by #584 and #589 all described cloning a camera, but no `Clone` impl
  existed in either mode. Cloning is cheap and shares the connection: the
  runtime task, its transport, the VISCA socket allocator, the command queue,
  and the write-only state cache are all reference counted, so both handles
  drive the same camera and commands from either are sequenced against each
  other. Teardown happens when the **last** handle drops — dropping a clone
  leaves the original working — while an explicit `shutdown()` still terminates
  the runtime for every handle. Per-handle state (camera ID, `timeout_config`
  view, `command_priority`) is copied at clone time and diverges afterwards,
  which is what makes the #589 emergency-stop pattern work on a camera shared
  behind an `Arc`: clone off a private handle, raise it to `Critical`, submit.
  The blocking `Camera` owns its transport and remains non-`Clone`.
- `CameraSession::into_inner()` on async sessions. `Connect::open_tcp_async()`
  and its siblings return a session, while `IntoDynCamera` is implemented for the
  owned `Camera`, so users of the convenience helpers could not reach
  `into_dyn()` at all — the only route was the verbose `Runtime::connect_tcp` +
  `CameraBuilder` path. Extraction is a handoff, not a close: the transport and
  the runtime task move with the returned camera, which then owns the teardown
  the session would have performed on drop (#588).

### Deprecated

- The blocking `CameraSession` surface is deprecated and will be removed in 2.0
  (#594). `CameraSession::new` is gated behind `mode-async` and is only reached
  through the async entry points, so no blocking caller could ever construct a
  `CameraSession<Blocking, ...>`; every blocking entry point returns
  `BlockingClient`, which remains the single blocking handle. The deprecation is
  applied per method on the blocking-only impl blocks — `camera`, `camera_mut`,
  `into_inner`, `close`, `raw`, the movement-detection methods (`await_idle`,
  `await_pan_tilt_idle`, `await_zoom_idle`, `await_focus_idle`, `is_moving`,
  `await_with_config`, `await_axes_idle`), the noun accessors (`power`, `zoom`,
  `pan_tilt`, `focus`, `exposure`, `white_balance`, `menu`, `presets`, `tally`,
  `system`, `image`), and the blocking `RawSender` methods (`send_bytes`,
  `execute`, `send_command`). The `CameraSession` type itself and the async
  session surface are unaffected and are not deprecated.

### Fixed

- Auto-focus sensitivity now sends and decodes Sony's documented values —
  `01` High, `02` Normal, and `03` Low — instead of the shifted `00`/`01`/`02`
  mapping (#733). Checked against the `CAM_AFSensitivity` command and inquiry
  rows in `docs/visca_reference.md` §§7.3 and 7.10 (R1).
- Bright Direct now uses `04 4D`; `04 0D` remains reserved for Bright
  Reset/Up/Down (#733). Checked against the Bright Direct row and erratum in
  `docs/visca_reference.md` §7.5 (R8).
- Pan/tilt limit Set/Clear now encodes the UpRight corner as `01`, with
  DownLeft remaining `00` (#733). Checked against the limit rows in
  `docs/visca_reference.md` §§8.4 and 9.4 (R6/R7).
- Picture-effect, focus-zone, and USB-audio inquiries now use `09 04 63`,
  `09 04 AA`, and `2A 02 A0 04`, respectively, and USB-audio replies decode
  `02` as on and `03` as off (#733). The legacy `ResolutionInquiry` API now
  rejects locally without sending because `09 04 63` is picture effect and no
  verified resolution opcode exists. Checked against the inquiry rows in
  `docs/visca_reference.md` §7.10 (R1).
- Command construction now tracks termination explicitly, preserving a
  trailing `FF` payload byte before appending the frame terminator; preset 255
  and direct-menu values ending in `FF` are no longer truncated (#733).
  Checked against the Sony message framing in `docs/visca_reference.md` §5.2
  (R7).
- `TiltSpeed` now accepts the full standard `00`–`18` value range, making
  speeds 21–24 reachable for profiles that advertise them (#733). Checked
  against the FR7 normal-speed row in `docs/visca_reference.md` §9.4 (R7).
- Sony VISCA-over-IP now maps device-setting commands to payload type `01 20`,
  control commands to `02 00`, and control replies to `02 01` (#733). Checked
  against the payload-type table in `docs/visca_reference.md` §5.2 (R7).
- Iris-position inquiry replies now assemble the documented two-nibble `pq`
  value instead of discarding the high nibble (#733). Checked against
  `CAM_IrisPosInq` in `docs/visca_reference.md` §7.10 (R1).
- White-balance inquiry decoding now accepts reply value `04` as ATW (#733).
  Checked against the FR7 white-balance mode row in
  `docs/visca_reference.md` §9.4 (R7).
- Four-byte pan/tilt position payloads now return a response-length error
  instead of fabricating `(0, 0)`; the shared decoder requires the documented
  eight-nibble position payload (#733). Checked against the pan/tilt position
  inquiry rows in `docs/visca_reference.md` §§7.10 and 8.5 (R1/R6).
- The Sony FR7 profile no longer advertises unsupported shared AE/iris,
  brightness, focus-zone, AF-sensitivity, noise-reduction, or picture-effect
  metadata and typed controls; raw/custom commands remain available (#733).
  Checked against the current FR7 command-surface audit in
  `docs/visca_reference.md` §9.4 (R7, Version 4.00).
- An ACK's explicit socket number is now authoritative when a camera reuses a
  socket after a lost Completion: the stale owner enters a bounded unconfirmed
  quarantine, while completion and cancel routing follow the socket the camera
  named. If correlation cannot be recovered, the stale request fails once with
  non-retryable `Error::UnsequencedCommandUnconfirmed` (#733). Checked against
  the ACK/socket semantics in `docs/visca_reference.md` §§6, 9.4, and 11.4
  (R7).
- The `Camera` documentation no longer claims a `Clone` that does not apply
  (#597). Both cfg blocks of the type-level docs stated "The `Camera` type is
  `Clone`" over a `camera.clone()` example, and the `runtime` module built its
  connection-pooling example on `Camera::clone()`. The async block now states
  the real contract — shared runtime and connection, per-handle timeout view and
  command priority, teardown on the last handle — and its example is a compiled
  `rust,no_run` doctest. The blocking block now says what is true: the blocking
  `Camera` owns its transport, is neither `Clone` nor `Sync`, and is shared by
  keeping the one `BlockingClient` behind an `Rc<RefCell<_>>` or `Arc<Mutex<_>>`
  (or by enabling `mode-async`). The connection-pool example is likewise a
  compiled doctest built on the real `Connect` + `into_inner` path.
- The `CameraBuilder` documentation no longer shows APIs that do not exist
  (#587). The `from_transport` example documented
  `Transport::tcp(...).build_async_with(runtime)`, but `Transport` and
  `NetTransportBuilder` are `cfg(not(feature = "mode-async"))` blocking-mode
  types and `build_async_with` exists nowhere in the crate. The module-level
  example used an undeclared `custom_transport` and called `shutdown()` on the
  `CameraSession` returned by `CameraConfig::open_async`, which only offers
  `close()`. All three `CameraBuilder` examples were wrapped in `ignore` fences,
  so `cargo test --doc` never compiled them. They are now `rust,no_run`
  doctests written against the real construction paths — `Runtime::connect_tcp`
  plus `TransportHandle` for async, and the blocking `Transport` builder for
  `from_transport_handle` — and are compiled on every run.
- The `mode-async,test-utils` feature combination (async mode with no runtime
  feature) now builds and tests cleanly. `issue_377_async_detection_test.rs`
  imported `transport::protocol_detection`, a module deleted when runtime
  protocol detection was replaced by compile-time envelope selection, and its
  `#![cfg(...)]` gate meant only this one uncovered combination ever built it.
  The dead test is retired; the `executor_selection` timeout-executor panic is
  allowed explicitly; `runtime_parity_test.rs` is gated on a real runtime so it
  no longer leaves unused items behind; and the never-executed
  `DeterministicExecutor` variants in `issue_339_timeout_behavior_test.rs` and
  `issue_371_cancel_camera_id_test.rs` are marked `#[ignore]` with an
  explanation, since they hang. A bare `mode-async,test-utils` cell was added to
  the CI feature matrix so runtime-free async test files cannot rot unnoticed
  again (#591).
- Deferred cancels in the async runtime no longer abort an unrelated command.
  The cancel outbox now records which command each queued cancel targets, and a
  cancel is dropped if the command has completed or the camera has reassigned
  its VISCA socket before the frame is sent (#574).
- Deferred cancels on a multi-camera transport are no longer dropped as stale
  (#602). VISCA sockets are camera-local, but the async cancel outbox
  re-validated each queued cancel with the camera-blind
  `find_command_on_socket`, which returns whichever camera has held that socket
  *number* longest. On a daisy chain an unrelated command on camera 1's socket 1
  shadowed camera 2's own socket 1, so camera 2's perfectly valid cancel was
  judged stale and silently discarded and its command ran on to completion or
  timeout. The re-validation is now camera-scoped. The staleness guard from #574
  is unchanged; it is simply evaluated against the right camera's state. The
  direction was always fail-safe — a mismatch could only drop a cancel, never
  emit one against another camera's command.
- Async cameras can control the on-screen menu again: `Camera::menu()` was
  defined only in the blocking `impl` block, so enabling `mode-async` removed
  the OSD menu accessor from the camera surface entirely (#575).
- Added `Camera::set_timeout_config()` to the async camera. Timeouts were fixed
  at construction time for async users; the new setter hands the configuration
  to the runtime loop, which re-evaluates deadlines against it on every
  housekeeping pass, so it also covers work already in flight.
- `DeterministicExecutor` can no longer silently trap timeout tests. Its
  `Executor::block_on` never advanced the virtual clock, so any future awaiting a
  timer parked forever; it now panics immediately and names the working
  alternatives. A new `DeterministicExecutor::run_until` drives a borrowing,
  non-`Send` future while running background tasks and advancing virtual time,
  and is the drop-in replacement used by the in-crate callers that previously
  went through `block_on`. The five never-executed `DeterministicExecutor`
  variants in `issue_339_timeout_behavior_test.rs` and
  `issue_371_cancel_camera_id_test.rs` are deleted rather than left `#[ignore]`d:
  per the #394 decision, timeout and cancel behaviour is tested on real runtimes,
  and the equivalent tokio tests in the same files already assert those
  guarantees. The one assertion without a tokio counterpart - a second command
  still succeeding after an intervening recv timeout - was ported to
  `runtime_resilient_to_timeout_errors_between_commands`. The orphan
  `src/testing/testkit/deterministic_executor_test.rs`, never declared as a
  module, is removed (#600).
- Replies from serial-chain addresses 2-7 are no longer rejected by the response
  decoder (#590). A VISCA device at address *n* answers with the high nibble
  `8 + n`, so camera 1 replies `0x90` and camera 7 replies `0xF0`; the decoder
  accepted only `0x9y`, and every ACK, completion, error, and data reply from
  the rest of a daisy chain was dropped as malformed, leaving those commands to
  time out. The full `0x90`-`0xFy` reply range is now decoded, the source
  address is carried through as a `CameraId`, and reply correlation uses it: on
  a transport carrying more than one camera a reply resolves against the sending
  camera's own sockets, ACK queue, and inquiry FIFO instead of matching by
  socket number across cameras. Single-camera behavior is unchanged - when at
  most one camera has work outstanding the address is not discriminating (IP
  cameras commonly answer `0x90` whatever address they were given) and the
  existing attribution runs as before. Lead bytes that are not reply addresses,
  including the `0x88` address-set traffic handled by the serial handshake, are
  still rejected as malformed.

## [1.1.0] - 2026-08-25

### Added

- Dynamic operation handles now expose `await_applied`, `await_settled`, and
  `detach` alongside ID-based cancellation. Public `OperationMetadata` and
  command-derived metadata keep applied-only versus targeted behavior aligned
  across blocking, async, and dynamic handles.
- Maintained blocking and Tokio operation-handle examples now demonstrate exact
  per-command deadlines, physical settling, and explicit detach/stop behavior.

#### Mode-Honest Operation Handles for Movement Commands (#539)

- Added a single `submit(command)` primitive on both async and blocking cameras
  that returns an operation handle which is genuine in either mode. This replaces
  the async-only `_op` handle surface with one unified path.
  - Async cameras return `InFlight`; blocking cameras return the new
    `BlockingInFlight`. `BlockingInFlight` drives completion **synchronously on
    the caller's thread** with no async executor involved. Both handle types
    expose the same lifecycle vocabulary, with signatures appropriate to their
    blocking or async mode.
  - `Camera::submit(command)` takes a prepared `ViscaCommand`, submits it as a
    command-derived targeted or applied-only operation, and returns its handle
    without waiting. Custom commands without metadata retain the conservative
    targeted/all-axes 1.x fallback.
    `Camera::submit_continuous(command)` does the same but marks a custom command
    as applied-only, with no well-defined settled state.
- Added handle completion methods with explicit *applied* vs *settled* semantics:
  - `await_applied(timeout)` resolves when the camera has accepted and
    protocol-completed the command. It is available on every handle — including
    applied-only operations — and is the method to use for a bounded deadman
    `STOP`.
  - `await_settled(timeout)` resolves when physical motion has ended. Both modes
    use exact operation completion when the profile supports it and bounded
    position polling otherwise. It is meaningful only for targeted moves;
    applied-only handles return `Error::NotSupported`.
  - `cancel()` requests scheduler-owned, ID/socket-safe cancellation. Queued
    commands can be removed before sending; sent commands use the protocol cancel
    path once their socket is known and the profile supports it. Success does not
    prove physical motion has stopped. `detach()` is the explicit fire-and-forget
    escape hatch.
- Added `OpKind` (`Targeted` / `Continuous`, where `Continuous` is the 1.x name
  for any applied-only operation) to describe whether an operation has a settled
  state, and re-exported it from `grafton_visca::camera`.
- Blocking movement detection (`is_moving_axes_with_deadline`) can now be called
  through a shared `&self` reference so it composes with the new handle waits.

### Fixed

- PTZOptics G2 sent-command cancellation now returns `Error::NotSupported`
  instead of transmitting a socket-cancel frame that tested G2 cameras reject.
  Queued commands remain locally cancellable; bounded continuous movement should
  use an explicit STOP command.
- Blocking deadline scheduling no longer passes a zero-duration receive timeout
  to platform sockets when command spacing has elapsed but inquiry spacing has
  not, avoiding a tight warning/error loop on real TCP transports.
- Operation-handle examples now snapshot and restore the complete pan/tilt/zoom
  pose, run cleanup after operation failures, and verify restoration before
  closing the session.
- Async runtime handles now retain unexpected terminal transport errors so work
  submitted after termination receives the original cause instead of a generic
  channel-closed error.

#### Complete Operation-Handle Semantics and Mode Parity (#539)

- Built-in command metadata is now the single source of truth for operation kind
  and affected axes across blocking, async, and dynamic handles.
- Async `await_settled` now matches blocking mode: it uses the exact command
  completion on profiles with operation-complete support and position polling
  otherwise, under one timeout budget spanning exact protocol completion and
  fallback settling.
- Blocking submission performs its initial synchronous dispatch before returning
  a handle, retains out-of-order results for multiple live handles, and uses the
  scheduler's protocol-aware cancellation path.
- The dynamic facade retains operation metadata and shares applied, settled,
  cancel, and detach semantics with the static handle surface.
- CI gates the declared Rust 1.88 MSRV and checks semver compatibility for the
  cfg-exclusive blocking and async/dynamic public surfaces separately.
- Release and API documentation now distinguishes lifecycle management from
  profile-aware command conversion, async queue acceptance from blocking initial
  dispatch, and cancellation requests from proof that physical motion stopped.

### Changed

- Clarified that TCP keepalive is an OS-level liveness mechanism rather than
  application-level VISCA traffic, and documented safe recovery from a closed
  connection.

#### Bounded Contextual Retry for Transient Inquiry Syntax Errors (#536)

- A VISCA `0x02` Syntax Error attributed to an **active built-in inquiry** is now
  treated as a transient camera-overload signal and retried by the scheduler with
  bounded backoff, reusing the existing per-category retry budget, backoff, and
  `RetryConfig::max_retry_duration`. Previously such inquiries failed immediately.
  This is a **narrow, contextual** retry — not general syntax-error retryability:
  - Command-side `0x02` remains terminal and fails immediately with
    `Error::SyntaxError`, with no retry queued.
  - Raw custom inquiries (`InquiryResponseSpec::Raw`) remain terminal by default,
    so malformed custom bytes are not hidden by silent retries.
  - `Error::SyntaxError.is_retryable()` is unchanged (still `false`); the decision
    lives in a single scheduler-owned classifier keyed on the raw error code plus
    live entry context (entry kind, response spec, lifecycle phase).
  - When the retry budget or max retry duration is exhausted, the operation fails
    with `SyntaxError` (wrapped in context), never a generic `Timeout`.
- Retry dispatch now re-enters the scheduler's normal send path instead of being
  sent directly by the runtime loops, so ready retries honor profile send pacing
  (`MIN_COMMAND_SPACING`, `MIN_INQUIRY_SPACING`), the max in-flight inquiry limit,
  and command socket capacity — for **all** retries, not just syntax-error retries.
- A retryable inquiry `0x02` also applies an inquiry-class cooldown, delaying the
  failed inquiry's resend and any other queued inquiry for the backoff window
  without pausing command traffic.

#### Operation-Handle Lifecycle (#539)

- Operation handles (`InFlight` and `BlockingInFlight`) are now `#[must_use]`, so
  directly ignoring a returned handle raises a lint. Rust does not enforce linear
  use after a handle is bound to a variable. **Dropping a handle never stops the
  command** — drop is equivalent to `detach`. Use `cancel()` for explicit
  cancellation.
- The deprecated concrete async `_op` handle methods and the new `submit`
  primitive now share a single internal submission implementation, so the
  handle-producing lifecycle paths cannot drift. The similarly named dyn trait
  methods remain the object-safe 1.x handle surface because `submit` is not
  object-safe.

### Deprecated

- The concrete async `_op` movement handle methods are deprecated ahead of the
  2.0 operation redesign:
  `pan_tilt_absolute_op`, `pan_tilt_relative_op`, `pan_tilt_home_op`,
  `pan_tilt_reset_op`, `set_zoom_op`, `set_zoom_normalized_op`,
  `set_zoom_normalized_in_domain_op`, `set_focus_op`, and `preset_recall_op`.
  They remain profile-aware, behavior-preserving shims throughout 1.x. When the
  equivalent command has already been constructed and profile-validated, prefer
  `submit(command)` plus `await_applied` / `await_settled`.
- `InFlight::await_completion` is deprecated in favor of `await_applied`, which
  makes the applied-versus-settled completion distinction explicit. The old name
  remains as a delegating shim and will be removed in 2.0.

##### Migration Notes

This release is source-compatible: existing code — including the `_op` methods
and `await_completion` — continues to compile and retains its documented
behavior, emitting only deprecation warnings. To migrate:

- Ordinary command-completion callers need no change: the ergonomic methods and
  noun accessors (`camera.pan_tilt().absolute(...)`, `camera.zoom().stop()`, …)
  are unchanged.
- Replace `handle.await_completion(timeout)` with `handle.await_applied(timeout)`.
- To obtain a handle for a command you can construct and validate directly —
  such as `PanTilt::Home` or `Zoom::Stop` — use
  `camera.submit(&command)` and drive it with `await_applied` / `await_settled`.
  Blocking callers gain a real handle here for the first time
  (`camera.submit(&command)?.await_applied(timeout)?`), which previously required
  a separate idle-polling wait.
- `submit` manages lifecycle but does not add the profile-aware conversion or
  validation performed by typed noun controls. For handles created from
  ergonomic inputs (degrees, normalized units, or preset IDs), the `_op` methods
  remain profile-aware compatibility shims throughout 1.x. Their final
  replacement is part of the coherent 2.0 operation API design.

Intended follow-up changes, targeted for the next major release (2.0) unless
noted:

- The deprecated concrete-camera `_op` methods and the static and dynamic
  `await_completion` compatibility aliases will then be removed. The dyn handle
  entry points will be redesigned with the rest of the operation API rather than
  removed without a replacement.
- The coarse operation markers will be split into targeted and applied-only
  variants so that calling `await_settled` on an applied-only handle becomes a
  compile error instead of a runtime `Error::NotSupported`.
- The public surface will move to typed consuming handles with compile-time
  targeted/applied-only completion constraints.

## [1.0.0] - 2026-06-13

### Changed
- Refocused the README, crate root documentation, and examples index around the
  stable camera-first 1.0 adoption path, with exhaustive support and protocol
  details routed to dedicated reference docs.
- Clarified that author hardware validation for the 1.0 built-in profiles is
  limited to PTZOptics brand cameras; other built-in profiles are source-backed
  and should be validated against target hardware and firmware.
- Expanded the release documentation checklist to include rustdoc and doctest
  verification across default and common optional feature sets.

### Fixed
- Classified syntax errors on inquiry responses as transient camera responses
  and logged them at warning level, while preserving error-level logging for
  command-side syntax errors.

## [0.13.0] - 2026-05-18

### Breaking Changes

#### Unambiguous Network Endpoint Parsing (#534)
- **BREAKING**: Bare IPv6 literals are no longer interpreted as host-plus-port endpoints. `2001:db8::1:5678` is treated as the IPv6 host `2001:db8::1:5678`; with a profile/default port it canonicalizes to `[2001:db8::1:5678]:<default>`.
- Explicit IPv6 ports now require brackets, for example `[2001:db8::1]:5678`. Missing ports without a profile/default port now return `Error::InvalidAddress` before DNS or socket work.
- Low-level TCP/UDP transport constructors and runtime adapter connectors now use the same endpoint grammar as camera-first connection paths. IPv6 zone identifiers are rejected explicitly.

#### Profile-Aware Direct Zoom Positioning (#529)
- **BREAKING**: Direct zoom setters now distinguish raw and normalized command paths. `set_zoom` accepts only a checked raw `ZoomPosition`; use `set_zoom_normalized(UnitInterval)` for optical normalized zoom and `set_zoom_normalized_in_domain(UnitInterval, ZoomDomain)` for documented optical-plus-digital ranges.
- **BREAKING**: Profile-independent `ZoomPosition` conversions from `f32`, `UnitInterval`, `Percentage`, and `Magnification` were removed. `Raw<u16>` conversion is now checked through `TryFrom<Raw<u16>>` and invalid raw values return an error instead of falling back to minimum zoom.
- **BREAKING**: `Capabilities::magnification_to_zoom_units` now returns `Result<u16, Error>` and rejects non-finite, below-1.0x, and out-of-range magnifications instead of silently clamping invalid values to wide zoom.
- Normalized zoom command conversion is now profile-aware, uses each profile's optical or digital maximum explicitly, and never falls back from `OpticalPlusDigital` to optical-only when no digital range is documented.
- Blocking, async, accessor, `_op`, and dyn-api zoom surfaces now share the same raw, optical-normalized, and domain-normalized semantics.

#### 1.0 Low-Level API Hardening (#528)
- **BREAKING**: Camera implementation submodules are no longer public extension points. Import the supported camera surface from `grafton_visca::camera` (`Connect`, `Camera`, `CameraBuilder`, `CameraConfig`, `TransportKind`, `TransportOptions`, `CommandId`, and operation/in-flight handle types) and import static control traits from the crate root, for example `grafton_visca::{PowerControl, ZoomControl}`.
- **BREAKING**: `Normalized` was removed in favor of the checked `UnitInterval` value type. Use `UnitInterval::new(value)?`, `UnitInterval::try_from(value)?`, `UnitInterval::ZERO`, or `UnitInterval::ONE`; invalid, NaN, and infinite values are rejected instead of being constructible through a public tuple field.
- **BREAKING**: `ViscaCommand::Response` was removed. Custom commands now implement only command encoding and kind metadata through `ViscaCommand`; typed custom inquiries implement `ResponseParser` for response typing and parsing.
- **BREAKING**: `CameraConfig::camera_id` and `CameraBuilder::camera_id` now accept `CameraId`. Use `try_camera_id(u8)` when converting a raw VISCA camera number from configuration or user input.
- **BREAKING**: Public extension enums that may grow after 1.0 are marked `#[non_exhaustive]`, including `Error`, command `Response`, transport policy enums, timeout categories, and dyn-api operation categories. Downstream exhaustive matches need a wildcard arm.
- API contract tests now cover the intentional public camera exports, hidden low-level camera modules, removal of `Normalized`, removal of `ViscaCommand::Response`, checked camera ID builders, and root-level control trait import paths.

#### Image Quality Profile Gates (#526)
- **BREAKING**: Removed the broad `ImageProcessingControl` typed bucket. Contrast and sharpness now use `ContrastControl` and `SharpnessControl`; unsupported profiles no longer compile for those setters or matching inquiries.
- **BREAKING**: Exposure brightness moved out of image-processing metadata. Use `BrightnessControl` / `BrightnessInquiryControl` and `Capabilities::exposure_brightness_range`; image luminance remains on `LuminanceControl` / `HasLuminanceControl`.
- **BREAKING**: `ImageProcessing::CONTRAST_RANGE` and `ImageProcessing::SHARPNESS_RANGE` are now `Option<Range<u8>>`; downstream profile impls should use `Some(range)` for source-backed controls and `None` when unsupported.
- **BREAKING**: `set_sharpness_mode`, typed image-freeze helpers, and ungated brightness/contrast/sharpness inquiry methods were removed from broad public traits. Raw `command::ImageFreeze` remains available for custom integrations.
- Runtime discovery now reports unsupported brightness, contrast, and sharpness ranges as `None` and computes `has_image_processing` from source-backed image-processing metadata instead of hardcoding `true`.
- Built-in profiles no longer use empty `0..0` range sentinels. `SonyEVIH100`, `SonyBRC300`, `NearusBRC300`, and `GenericVisca` do not expose typed contrast/sharpness APIs unless source-backed metadata is added.
- PTZOptics sharpness command encoding now accepts the profile-supported `0x00..=0x0F` range instead of rejecting values above `0x0B`.

#### Exclusive API Mode Selection (#525)
- **BREAKING**: Removed the misleading public `mode-blocking` feature. Blocking is now documented as the baseline build when `mode-async` is not enabled.
- Builds that request `mode-blocking` now fail with Cargo's unknown-feature error, including combinations such as `mode-async,mode-blocking` or `runtime-tokio,mode-blocking`.
- The supported feature matrix now validates blocking with `cargo test --no-default-features`; async remains selected through `mode-async`, `runtime-tokio`, or `runtime-smol`.
- API contract tests now cover the intentional exclusive public surfaces: blocking types and construction methods are unavailable in async builds, and async types and construction methods are unavailable in blocking builds.

#### Public API Freeze and Camera-First Convergence (#509, #510)
- **BREAKING**: Blocking camera construction now returns the ergonomic `BlockingClient<P, Tr>` surface consistently; `CameraConfig::open_blocking()`, `CameraConfig::open_serial_blocking()`, blocking `CameraBuilder::open()`, and `CameraBuilder::build_blocking()` no longer expose the raw mode-generic camera type
- **BREAKING**: `BlockingCamera<P, Tr>` now aliases `BlockingClient<P, Tr>`, making noun accessors such as `camera.power().on()?` and `camera.pan_tilt().home()?` the canonical blocking API
- **BREAKING**: Low-level camera implementation modules are no longer public extension points; camera construction/session types remain available through `grafton_visca::camera`, and static control traits remain available through root-level re-exports such as `grafton_visca::PowerControl` and `grafton_visca::ZoomControl`
- **BREAKING**: Runtime scheduler internals are no longer part of the production public API; `runtime::RuntimeHandle`, `runtime::Priority`, and scheduler submodules are hidden, with test-only hooks available under `runtime::testing` when `test-utils` is enabled
- **BREAKING**: Transport implementation modules such as `transport::builder`, `transport::buffer`, `transport::blocking_transport`, `transport::address`, and `transport::envelope` are hidden; supported transport configuration and extension types are re-exported from `grafton_visca::transport`
- **BREAKING**: The `command::encode` implementation module is hidden; raw command extensions should import `ViscaCommand`, `CommandKind`, and `InquiryKind` from `grafton_visca::command`
- **BREAKING**: Command category modules such as `command::zoom`, `command::preset`, `command::resolution`, `command::response`, `command::typed`, and `command::inquiry` are no longer public API; supported low-level command, response, parser, and inquiry types are re-exported from `grafton_visca::command`
- **BREAKING**: `grafton_visca::testing` is exported only with `test-utils` enabled; `runtime-tokio` alone no longer exposes the camera simulator or deterministic test helpers
- **BREAKING**: The unused `MotionGuard` helper and low-level `runtime_demo_lowlevel` example were removed; use explicit camera accessors such as `camera.zoom().stop()` and the high-level `runtime_demo` example instead
- **BREAKING**: The direct blocking `nd_filter()` inquiry method was removed to reserve `camera.nd_filter()` for the camera-first ND filter accessor; use `camera.nd_filter().position()?`

#### Optional Vendor Control Capability Gates (#518)
- **BREAKING**: Optional vendor feature traits were split into runtime metadata traits (`NdFilterMetadata`, `MotionSyncMetadata`, `VariableSpeedMetadata`) and explicit typed API support markers (`HasNdFilter`, `HasMotionSync`, `HasVariableSpeed`)
- **BREAKING**: Unsupported typed vendor controls no longer compile for profiles that only carry unsupported metadata defaults; for example, `PtzOpticsG2.nd_filter()`, `PtzOpticsG2.motion_sync()`, `GenericVisca.motion_sync()`, and `SonyFR7.motion_sync()` are no longer available
- **BREAKING**: ND filter inquiries were removed from broad all-profile inquiry paths and are now gated with the ND filter support marker through `NdFilterInquiryControl`
- `Profile` still requires optional-feature metadata so `Capabilities::from_profile::<P>()` can report `has_nd_filter`, `has_motion_sync`, `has_variable_speed`, `nd_filter_type`, and `max_motion_sync_speed` for every built-in profile
- Built-in typed support markers now follow the documented model capabilities: `SonyFR7` supports typed ND filter and variable speed controls; built-in PTZOptics profiles remain unmarked for typed Motion Sync because the current model capability specs do not establish that support; `GenericVisca` and other built-ins remain unmarked for these optional vendor controls
- Built-in profiles now report generic `SUPPORTS_ONE_PUSH_FOCUS = false` unless the reference docs establish that exact capability; FR7 still exposes its separate Push AF support through `HasPushAutoFocus`
- Added contributor guidance for source-backed camera profile capability changes, including metadata/support-marker decisions and required test coverage
- Raw/custom VISCA command extension APIs remain profile-agnostic escape hatches for advanced integrations

##### Migration Notes

The main semantic change is that optional vendor metadata no longer implies typed API support. Before this change, blanket implementations made support markers follow optional feature traits automatically. After this change, metadata traits (`NdFilterMetadata`, `MotionSyncMetadata`, `VariableSpeedMetadata`) feed runtime discovery, and explicit support markers (`HasNdFilter`, `HasMotionSync`, `HasVariableSpeed`, `HasPushAutoFocus`) are the source of truth for typed controls. The removed blanket implementations had this shape:

```rust
impl<T: ProfileMetadata + NdFilter> HasNdFilter for T {}
impl<T: ProfileMetadata + MotionSync> HasMotionSync for T {}
impl<T: ProfileMetadata + VariableSpeed> HasVariableSpeed for T {}
```

Profile authors must now opt into typed surfaces deliberately:

```rust
impl NdFilterMetadata for MyProfile {
    const ND_MODE: NdFilterMode = NdFilterMode::Variable;
}
impl HasNdFilter for MyProfile {}
```

Method and bound migrations:

```diff
-use grafton_visca::InquiryControl;
+use grafton_visca::{
+    capabilities::HasNdFilter,
+    NdFilterInquiryControl,
+};

-where P: Profile + Default, Camera<M, P, Tr, Exec>: InquiryControl<Mode = M>
+where P: Profile + HasNdFilter + Default, Camera<M, P, Tr, Exec>: NdFilterInquiryControl<Mode = M>
 let position = camera.nd_filter_position().await?;
```

```diff
-use grafton_visca::InquiryControl;
+use grafton_visca::{
+    capabilities::HasMotionSync,
+    MotionSyncControl,
+};

-where P: Profile + Default, Camera<M, P, Tr, Exec>: InquiryControl<Mode = M>
+where P: Profile + HasMotionSync + Default, Camera<M, P, Tr, Exec>: MotionSyncControl<Mode = M>
 let mode = camera.motion_sync_mode().await?;
```

```diff
-use grafton_visca::VariableSpeedControl;
+use grafton_visca::{
+    capabilities::HasVariableSpeed,
+    VariableSpeedControl,
+};

-where P: Profile + Default, Camera<M, P, Tr, Exec>: VariableSpeedControl<Mode = M>
+where P: Profile + HasVariableSpeed + Default, Camera<M, P, Tr, Exec>: VariableSpeedControl<Mode = M>
 camera.set_variable_speed_mode(VariableSpeedMode::Fine50).await?;
```

Generic wrappers that forwarded every camera operation through one `P: Profile + Default` bound need feature-specific impl blocks or bounds. For example:

```diff
 impl<P, Tr> CameraWrapper<P, Tr>
-where P: Profile + Default
+where P: Profile + HasNdFilter + Default
 {
     pub async fn nd_position(&self) -> Result<NdFilterPosition, Error> {
         self.camera.nd_filter().position().await
     }
 }
```

If the old wrapper is left as `P: Profile + Default`, errors will look like:

```text
error[E0277]: the trait bound `P: HasNdFilter` is not satisfied
help: consider further restricting type parameter `P` with trait `HasNdFilter`
```

Downstream `Arc<dyn ...>` facades are the architectural migration point. If a single trait object currently exposes ND filter, Motion Sync, and variable-speed methods for every profile, split the facade into a base trait plus optional capability objects:

```rust
use grafton_visca::mode::BoxFuture;

pub trait CameraOps: Send + Sync {
    fn capabilities(&self) -> &Capabilities;
    fn nd_filter(&self) -> Option<Arc<dyn NdFilterOps>>;
    fn motion_sync(&self) -> Option<Arc<dyn MotionSyncOps>>;
    fn variable_speed(&self) -> Option<Arc<dyn VariableSpeedOps>>;
}

pub trait NdFilterOps: Send + Sync {
    fn position(&self) -> BoxFuture<'_, Result<NdFilterPosition, Error>>;
}
```

The empty support markers are dyn-compatible but are compile-time profile markers, not operation facades. The static control traits are usable with dyn dispatch only when the associated `Mode` is fixed, for example `dyn NdFilterInquiryControl<Mode = Async>`. They are not a replacement for a runtime capability fan-out. For public object-safe facades, use the `dyn-api` feature where it covers the operation, or mirror its boxed-future style. Downstream traits that use `async fn` or RPITIT return types are not dyn-compatible; return `BoxFuture` instead.

Built-in typed support markers after this change:

| Profile | `HasNdFilter` | `HasMotionSync` | `HasVariableSpeed` | `HasPushAutoFocus` |
| ------- | ------------- | --------------- | ------------------ | ------------------ |
| `GenericVisca` | no | no | no | no |
| `PtzOpticsG2` | no | no | no | no |
| `PtzOpticsG3` | no | no | no | no |
| `PtzOptics30X` | no | no | no | no |
| `SonyFR7` | yes | no | yes | yes |
| `SonyBRCH900` | no | no | no | no |
| `SonyEVIH100` | no | no | no | no |
| `SonyBRC300` | no | no | no | no |
| `NearusBRC300` | no | no | no | no |

Downstream projects can catch this class of breakage with compile-fail fixtures that mirror the crate's `tests/api_contract/fail/*optional*` cases: assert that unsupported built-in profiles cannot call optional typed accessors, and assert that wrappers requiring typed ND or variable speed include `HasNdFilter` or `HasVariableSpeed` bounds. When auditing facade changes, `cargo +nightly rustc -- -Z print-type-sizes` can help confirm that boxed-future or trait-object changes did not accidentally grow hot-path wrapper types.

If this gating model ships in a pre-1.0 release before the final cutover, prefer a staged path with deprecated forwarding aliases or a temporary `--cfg unstable_gates`-style opt-in so downstreams can land generic-bound changes and dyn-facade splits separately.

#### Profile Sub-Capability Gates (#521)
- **BREAKING**: Broad static control traits were decomposed so profile-specific unsupported sub-capabilities no longer compile for built-in profiles that lack source-backed support.
- **BREAKING**: `ZoomControl` now contains baseline tele/wide/stop only. Direct absolute zoom moved to `DirectZoomControl`, VISCA digital zoom toggle moved to `DigitalZoomControl`, and optical-plus-digital normalized positioning moved to `DigitalZoomRangeControl`.
- **BREAKING**: Iris-priority mode and iris set/reset/up/down moved from `ExposureControl` to `IrisControl`; iris value inquiry moved from `InquiryControl` to `IrisInquiryControl`.
- **BREAKING**: One-push focus, PTZOptics snap focus, focus zone, AF sensitivity, and focus near-limit inquiry are now exposed through marker-gated traits instead of the broad focus/inquiry traits.
- **BREAKING**: Backlight, WDR/dynamic range, exposure-compensation inquiries, one-push white balance, ATW, AWB sensitivity, color temperature, RGB gain/tuning, flip/mirror, saturation, hue, luminance, gamma, noise reduction, and picture effects moved out of broad exposure/color/white-balance/image/inquiry traits into marker-gated subcontrol traits.
- `PtzOpticsG2`, `PtzOpticsG3`, and `PtzOptics30X` no longer expose typed VISCA digital zoom toggle, optical-plus-digital zoom positioning, one-push focus, or snap focus. Their raw command escape hatches remain available.
- `GenericVisca` no longer exposes typed backlight/WDR, color-temperature, RGB gain/tuning, image flip/mirror, noise-reduction, or picture-effect APIs; those command bytes remain reachable through raw VISCA escape hatches.
- `PtzOpticsG2`, `PtzOpticsG3`, `PtzOptics30X`, `SonyFR7`, and `SonyBRCH900` expose typed iris APIs through explicit support markers; `GenericVisca`, Sony BRC/EVI, and Nearus profiles retain iris support where their metadata has an iris range.
- `PtzOpticsG2`, `PtzOpticsG3`, and `PtzOptics30X` now expose typed picture-effect controls for the validated VISCA picture-effect command family.
- `PictureEffectCommand` now sends only source-backed named modes (`Off` and `BlackAndWhite`); use `PictureEffectMode::Unknown(value)` for model-specific raw picture-effect values.
- Sony-encapsulated profiles now report `supports_tcp() == false`; the consolidated reference validates Sony VISCA-over-IP over UDP `52381`.
- Color-temperature support now follows the checked-in VISCA reference: PTZOptics G2/G3/30X, Sony BRC-H900, and Sony EVI-H100 expose typed color-temperature APIs; Sony FR7 does not.
- Direct zoom positioning now validates raw positions against the selected profile range before encoding, so a profile without digital zoom support cannot send an out-of-profile digital-range direct zoom command through the typed API.
- PTZOptics G2/G3/30X profiles now expose the validated AF zone command and inquiry, while PTZOptics G3/30X no longer expose focus-near-limit inquiry support that is not validated for PTZOptics in the consolidated reference.
- PTZOptics raw VISCA preset validation now uses the documented `0-127` command-table range for G2/G3/30X; higher serial/IP preset capacity remains an out-of-band device capability until raw VISCA values above `0x7F` are target-tested.
- PTZOptics30X direct zoom validation now uses the standard `0x4000` optical endpoint instead of the Axis-only `0x7AC0` digital endpoint.
- `dyn-api` remains profile-erased and now rejects unsupported digital zoom, one-push focus, focus zone, and AF sensitivity requests before command construction.

#### Built-In Tally Capability Gate (#524)
- **BREAKING**: Built-in profiles now expose typed tally accessors only when the centralized profile registry grants `HasTally`; `GenericVisca` and PTZOptics profiles no longer compile with `camera.tally()` or direct typed tally inquiry helpers.
- **BREAKING**: Tally control traits now require `P: HasTally`; generic callers must add `grafton_visca::capabilities::HasTally` when they intentionally target tally-capable profiles.
- **BREAKING**: The former `InquiryControl::tally_light_status` path was removed; use `TallyControl::tally_status` or the camera-first `camera.tally().status()` accessor, both gated by `HasTally`.
- Sony FR7 and BRC-H900 retain typed tally controls and inquiries through explicit registry-backed `HasTally` support.
- Raw/custom VISCA command extension APIs remain available for integrations that need to send vendor-specific tally bytes outside the typed support matrix.
- Added a profile-first capability marker matrix to `docs/camera_profile_support.md` so downstreams can see which built-in profiles implement `HasTally` and other typed support markers.

##### Migration Notes

Before:

```rust
use grafton_visca::InquiryControl;

where
    P: Profile + Default,
    Camera<M, P, Tr, Exec>: InquiryControl<Mode = M>,
{
    let status = camera.tally_light_status().await?;
}
```

After:

```rust
use grafton_visca::capabilities::HasTally;
use grafton_visca::TallyControl;

where
    P: Profile + HasTally + Default,
    Camera<M, P, Tr, Exec>: TallyControl<Mode = M>,
{
    let status = camera.tally_status().await?;
    // or: let status = camera.tally().status().await?;
}
```

Capability-gated control traits cannot be required by a heterogeneous dyn-erased
aggregate unless every profile behind that aggregate implements the marker. Use
optional accessors, runtime feature detection through `Capabilities`, or split
the aggregate into a base trait plus capability-specific extension traits.

#### Granular Iris Capability Modelling
- **BREAKING**: `Exposure::IRIS_RANGE` changed from `Range<u16>` to `Option<Range<u16>>`; downstream `impl Exposure` blocks must wrap their range in `Some(...)` or use `None` for cameras that lack iris control
- **BREAKING**: `Capabilities::iris_range` changed from `RangeInclusive<u16>` to `Option<RangeInclusive<u16>>`
- **BREAKING**: `Capabilities` struct is now `#[non_exhaustive]`; use `Capabilities::from_profile::<P>()` instead of struct literals

#### Removal of `runtime-async-std` Compatibility Alias
- **BREAKING**: The `runtime-async-std` feature, `AsyncStdRuntime`, `AsyncStdExecutor`, `AsyncStdCamera`, and `runtime_adapters::async_std` module have been removed
- **Migration**: Replace `runtime-async-std` with `runtime-smol` in `Cargo.toml`; replace `AsyncStdRuntime::new()` with `SmolRuntime::new()`
- CI, pre-commit hooks, and documentation no longer reference async-std

#### First-Class `dyn-api` Contract (#514)
- **BREAKING**: `DynCameraControl` now exposes direct control-family accessors (`pan_tilt()`, `zoom()`, `focus()`, `presets()`, and `motion()`) plus `capabilities()` for runtime feature discovery; the old optional `as_*` accessor shape was removed
- **BREAKING**: `InFlightDyn::await_completion()` is a one-shot wait on the command's own VISCA response future, matching the static `InFlight` contract instead of approximating completion through category-level idle polling
- Dynamic movement timeout parameters now apply to command completion responses consistently; physical idle waits are available explicitly through `DynMotionControl::await_idle()` and the axis-specific idle wait methods
- Dynamic in-flight handles now preserve command errors, cancellation results, and timeout behavior from the static response future

#### Executor Timeout Surface Slimming
- **BREAKING**: `Executor::timeout_owned()` was removed; executor implementors now provide only the borrowed `Executor::timeout()` timeout primitive, eliminating the duplicate owned/object-safe timeout path

#### Runtime Transport Bounds
- **BREAKING**: `Runtime::{TcpTransport,UdpTransport}` and `RuntimeSerial::SerialTransport` now require `Sync` in addition to `Send`, matching the camera control surface returned by `Connect` and `CameraConfig`

### Added

#### Blocking Camera-First Accessors (#510)
- Added blocking noun accessors for power, zoom, pan/tilt, focus, exposure, white balance, image processing, presets, tally, system, menu, ND filter, motion sync, and advanced inquiries
- Blocking accessors return `Result<T, Error>` directly, eliminating `.block()` from the canonical blocking flow while preserving async accessor parity
- Added missing white-balance accessor operations for one-push mode, ATW mode, and color-temperature mode
- Added compile-time API contract coverage for the frozen camera-first construction path, blocking accessor surface, root-level control trait re-exports, command-root extension API, hidden implementation modules, and `test-utils` gating

#### 1.0 API Contract Tests (#512)
- Expanded the API stability suite from compile-presence checks into explicit 1.0 contract assertions for public value wrappers, profile capabilities, serialization/schema/type-generation features, and runtime/transport-gated public entry points
- Added feature-specific compile contracts for async camera-first sessions, blocking serial, Tokio serial, `dyn-api`, and `test-utils` so supported feature surfaces fail loudly when their public API drifts
- Added compile-fail contracts proving unsupported optional vendor controls and support-marker bounds stay unavailable for unsupported profiles

#### Per-Profile Iris and Exposure-Mode Support
- New `Exposure::EXPOSURE_MODES` associated constant lets each profile declare which exposure modes the hardware accepts (defaults to all five standard modes)
- New `ExposureExt::supports_exposure_mode()` and `ExposureExt::supports_iris_control()` helper methods
- New `Capabilities::has_iris_control` field and `Capabilities::supports_exposure_mode()` convenience method for runtime feature gating
- Runtime guards in `set_exposure_mode()`, `set_iris()`, `reset_iris()`, and `iris_inquiry()` now return `Error::FeatureNotSupported` for unsupported profiles instead of sending a command the camera will reject

### Changed

#### Centralized Built-In Profile Registry (#524)
- Built-in profile definitions now come from one crate-private typed registry that generates profile structs, capability metadata, typed support marker impls, `ProfileId`, `ProfileGroup`, and registry invariant tests.
- `Capabilities::from_profile::<P>()`, profile IDs/groups, typed support markers, and README support matrices are mechanically checked against the same registry for every built-in profile.
- The profile support documentation no longer claims PTZOptics digital zoom support or PTZOptics Motion Sync support that is not established by the checked-in model references.
- Built-in profile capability changes now require registry evidence for intentionally unsupported optional typed surfaces, reducing the risk of stale hand-written support tables.

#### Built-In Inquiry Metadata Registry Cleanup (#522)
- Built-in inquiry commands now use one crate-local metadata table as the source of truth for response discriminants, decoded response data, dispatch, zero-sized query command structs, canonical bytes, typed response conversions, and accessor metadata.
- The built-in inquiry generator now classifies queryable, decode-only, aliased, and alternate-interpretation inquiries explicitly so intentional command-sharing and non-queryable responses are documented in code.
- Generated inquiry accessors now carry their profile capability gates in metadata, keeping broad inquiry cleanup and optional subcontrol gates aligned with API contract tests.
- The public `ViscaInquiry` derive macro remains available for downstream extension commands, while built-in inquiries use the internal registry instead of duplicating metadata through the public derive path.

#### Protocol Reference Consolidation
- Consolidated the PTZOptics, Axis, Sony protocol-resolution, and previous unified VISCA notes into `docs/visca_reference.md`.
- README, contributor, example, and profile-support documentation now point contributors to the consolidated VISCA reference as the source of protocol evidence for built-in profile changes.

#### Scheduler Command/Inquiry State Split (#508)
- Runtime scheduler state is now split into distinct command and inquiry entries instead of a shared mixed state bag
- Commands own ACK, socket, retry, and cancellation state; inquiries own reply correlation, response typing, and inquiry retry state
- Inquiry response type is required when an inquiry enters active scheduler state, and inquiry handling no longer depends on debug-only kind assertions
- Tests now cover legal command/inquiry invariants only, including that inquiry entries cannot carry cancellation state
- Removed the stale scheduler send-failure rollback helper and compile feature-specific scheduler internals only where they are used

#### Documentation and Examples Aligned for v1.0 (#509, #510)
- README, crate docs, prelude docs, and examples now present `Connect` plus camera-first accessors as the primary API for both blocking and async users
- Installation snippets now target the v1 line and remove stale pre-release/0.x caveats
- Blocking and async examples were updated away from direct trait-method calls toward the long-term `camera.power()`, `camera.zoom()`, `camera.pan_tilt()`, and related accessor style
- The examples guide no longer presents direct runtime-handle usage as application-facing API

#### 1.0 Support Matrix (#513, #514)
- README and contributor docs now declare the supported runtime, transport, profile, and optional-feature matrix for the 1.0 contract
- Compatibility-only feature unions are documented separately from supported contract rows, so CI coverage for dependency-graph combinations does not imply additional public API promises
- CI feature coverage now includes explicit blocking detection, blocking serial, Tokio serial, serde/schemars/ts-rs, dyn-api, and Tokio/smol runtime coexistence entries
- `dyn-api` is treated as a first-class 1.0 feature with public API contract coverage plus Tokio and smol runtime integration tests
- README, crate docs, and examples now document the profile-gated vendor control matrix separately from runtime capability metadata

#### PTZOptics Profiles Follow Reference-Backed Iris Support
- PTZOptics G2, G3, and 30X profiles now set `IRIS_RANGE: Some(0x00..0x0D)` and include `ExposureMode::Iris`, matching the consolidated reference's iris-priority, direct iris, and iris inquiry rows
- Sony and generic VISCA profiles retain their existing iris support unchanged

#### Dependency Refresh
- Updated dependency requirements for `bytes`, `smallvec`, `serde_with`, `serialport`, `tokio`, and `async-executor`.
- Removed unused `chrono` and `hex` dependencies from the crate manifest.

### Fixed

#### Runtime Boundary Shutdown Semantics (#523)
- Async runtime handles now fail new command, inquiry, completion-subscription, and metrics requests immediately with `Error::RuntimeShutdown` after shutdown begins.
- Explicit runtime shutdown now fails accepted and queued work, replies to pending control requests, drops completion subscribers, and exits the runtime loop without relying on data-plane channel capacity.
- Cancellation and shutdown requests now use an urgent control path selected ahead of normal control traffic, preserving liveness even when the bounded submission queue is full.
- Regression coverage now exercises runtime shutdown, termination cleanup, cancellation ID validity after bounded submission, and runtime-boundary behavior across the async control surface.

## [0.12.0] - 2026-03-22

### Breaking Changes

#### `CameraConfig` Now Owns Full `TransportConfig`
- **BREAKING**: `CameraConfig` now stores and applies a full `TransportConfig` across TCP, UDP, blocking serial, and Tokio serial transports
- `retry_config()` replaces `retries()`
- Transport-specific defaults are now derived from the active transport instead of being split across separate configuration paths

### Deprecated

#### `runtime-async-std` Compatibility Alias
- `runtime-async-std` is now a deprecated compatibility alias to `runtime-smol` and will be removed in `0.13.0`
- `AsyncStdRuntime`, `AsyncStdExecutor`, and `runtime_adapters::async_std` remain available in this release to ease migration
- Builds that enable `runtime-async-std` now emit a cargo warning directing new code to `runtime-smol`

### Added

#### Full Cross-Runtime TCP Keepalive Support
- TCP keepalive is now fully applied for Tokio, smol, the deprecated `runtime-async-std` compatibility alias, and blocking TCP transports
- New `TcpKeepaliveConfig` policy type with builder support via `tcp_keepalive(TcpKeepaliveConfig)` and `disable_tcp_keepalive()`
- Default TCP transport configuration now enables keepalive consistently across all supported runtimes

### Changed

#### Transport Socket Option Unification
- Shared TCP and UDP socket option handling now lives in a common transport module instead of being duplicated per runtime
- Runtime-specific TCP connectors now flow through the same socket-option application path, removing unsupported keepalive fallbacks
- Serial transport defaults now use consistent buffer sizing across blocking and Tokio implementations

#### Structured TCP Keepalive Policy
- TCP keepalive configuration now uses `Option<TcpKeepaliveConfig>` instead of a raw duration, allowing the idle period and probe interval to be tuned separately
- `TcpKeepaliveConfig::default()` now provides the long-lived VISCA TCP policy used by default transport configurations

#### Maintained Socket Options Backend
- Updated the internal TCP socket option plumbing to the maintained `socket2` 0.6 API line

### Fixed

#### Documentation Alignment
- Refreshed README, examples guide, contributor guide, and crate/module docs to match the current feature names and explicit runtime-selection model
- Updated transport-configuration guidance to use `CameraConfig`, `TransportConfig`, and the current `CameraBuilder::with_executor(...).from_transport(...)` flow

#### PTZOptics Sharpness Range Validation
- PTZOptics G2, G3, and 30X sharpness validation now consistently accepts `0x00..=0x0F` in the model-aware constructors and validators
- Added regression coverage for accepted `0x0F` and rejected `0x10` sharpness levels

#### PTZOptics Digital Zoom and Runtime Error Visibility
- PTZOptics G2, G3, and 30X profiles no longer advertise VISCA digital zoom support because the cameras reject the command and may close the TCP connection afterward
- Capability discovery and regression tests now reflect PTZOptics digital zoom as unsupported
- Background runtime loop exits and connection-closed transport failures are now surfaced through error-level logging instead of being silently discarded

## [0.11.0] - 2026-02-28

### Breaking Changes

#### `InquirySupport` Enum Replaces `SUPPORTS_INQUIRY: bool` (#498)
- **BREAKING**: `ProfileMetadata::SUPPORTS_INQUIRY: bool` replaced with `ProfileMetadata::INQUIRY_SUPPORT: InquirySupport`
- New `InquirySupport` enum with three variants: `Full`, `Partial`, `None`
- Derives `Debug, Clone, Copy, PartialEq, Eq, Hash` plus `serde`, `schemars`, `ts-rs` when feature-gated
- Default is `InquirySupport::Full` (most VISCA cameras support all inquiries)
- Profile assignments:
  - `Full`: PtzOpticsG2, PtzOpticsG3, PtzOptics30X, SonyFR7, SonyBRCH900 (hardware-confirmed)
  - `Partial`: GenericVisca, SonyEVIH100, SonyBRC300, NearusBRC300
- Added `ProfileId::inquiry_support()` and `ProfileGroup::inquiry_support()` runtime query methods
- `Capabilities` struct: `supports_inquiry: bool` replaced with `inquiry_support: InquirySupport`
- Added `Capabilities::has_full_inquiry_support()` convenience method

#### Extended `Profile` Supertrait (#498)
- **BREAKING**: `Profile` supertrait now requires `MotionSync + NdFilter + VariableSpeed`
- All three traits have sensible defaults, so existing `impl Profile for T {}` blocks continue to work
- `NdFilter` trait now has default associated constants (`ND_MODE = NdFilterMode::None`, `ND_STEPS = None`)
- `Capabilities::from_profile` now reads trait data instead of hardcoded false values:
  - `has_nd_filter` — from `P::ND_MODE`
  - `nd_filter_type` — from `P::ND_MODE` variant
  - `has_motion_sync` / `max_motion_sync_speed` — from `P::SUPPORTS_MOTION_SYNC` / `P::MAX_MOTION_SYNC_SPEED`
  - `has_variable_speed` — from `P::SUPPORTS_VARIABLE_SPEED`
  - `has_direct_menu_control` — from `P::SUPPORTS_DIRECT_CONTROL`
  - `supports_wake_on_lan` — from `P::SUPPORTS_WAKE_ON_LAN`

#### Zoom Position Type Range Expanded (#494)
- `ZoomPosition` max changed from `0x7000` to `0x7FFF` to support all profile-declared zoom ranges (e.g., `PtzOptics30X` at `0x7AC0`, digital zoom at `0x7FFF`)
- Removed global `ZoomPosition::MAX_OPTICAL` and `ZoomPosition::MAX_DIGITAL` constants — use profile capability constants (`P::OPTICAL_ZOOM_MAX`, `P::DIGITAL_ZOOM_MAX`) instead
- Zoom normalization (`from_normalized`, `to_normalized`) now requires profile max parameters instead of using global constants
- Removed `push_visca_u14` builder method (only caller was zoom, which now uses `push_visca_u16`)

#### `InquiryData` Contrast/Luminance Variants (#500)
- **BREAKING**: `InquiryData::Contrast(u8)` and `InquiryData::Luminance(u8)` tuple variants changed to struct variants with named `level: u8` field
- Pattern matching must use `InquiryData::Contrast { level }` / `InquiryData::Luminance { level }` instead of `InquiryData::Contrast(val)` / `InquiryData::Luminance(val)`

#### Inquiry Byte Corrections
- `RED_GAIN` inquiry corrected from `0x0A, 0x12` to `0x04, 0x43` — responses may differ from previous (incorrect) queries
- `BLUE_GAIN` inquiry corrected from `0x0A, 0x13` to `0x04, 0x44`
- `AUTO_WB_SENSITIVITY` inquiry corrected from `0x04, 0x59` to `0x04, 0xA9`
- `RED_TUNING` / `BLUE_TUNING` inquiry constants are now aliases for `RED_GAIN` / `BLUE_GAIN` (same register)

#### Color Inquiry Decoder Format Changes
- **BREAKING**: `ColorTemperature` inquiry response decoder changed from 4-nibble to 1-byte raw parsing to match PTZOptics G2 wire format
- **BREAKING**: `RedChannel`/`BlueChannel` inquiry decoders changed from 1-byte signed offset (`i8`) to 4-nibble absolute gain (`u8`) — parsed values will differ
- `RedTuning`/`BlueTuning` inquiry decoders changed from 1-byte raw to 4-nibble with offset
- `RedGainInquiry` and `BlueGainInquiry` converted from derive macro to manual `ResponseParser` impls

#### Removed `has_exposure_mode_inquiry` from `Capabilities`
- **BREAKING**: `has_exposure_mode_inquiry` field removed from `Capabilities` struct — the flag was universally true and never checked before sending the inquiry
- `SUPPORTS_EXPOSURE_MODE_INQUIRY` constant removed from the `Exposure` trait
- `HasAutoExposure` marker trait removed (defined for 5 profiles but never used as a trait bound)

#### Dead Marker Traits Removed
- **BREAKING**: 11 marker traits removed that were defined and implemented but never used as trait bounds (~40 manual `impl` blocks)
- `SUPPORTS_AUTO_EXPOSURE` flag removed from `Exposure` trait (was universally `true`, never checked)

#### Dependency Major Version Bumps
- `ts-rs` upgraded from 11 to 12 — downstream code using the `ts-rs` feature may need updates for the new `Config` parameter in test APIs
- `flume` upgraded from 0.11 to 0.12
- `schemars` upgraded from 1.1 to 1.2

### Added

#### Hardware Integration Test (#498)
- New `tests/hardware_inquiry_test.rs` for validating VISCA inquiries against a real PTZOptics G2 camera
- Tests are `#[ignore]` by default — run with `VISCA_CAMERA_IP=192.168.0.110 cargo test --test hardware_inquiry_test -- --ignored --nocapture --test-threads=1`
- Comprehensive `test_all_inquiries_succeed` test categorizes results as OK, KNOWN_MISMATCH (parser bug), or FAIL (unexpected)
- Hardware validation confirmed 24/28 inquiries parse correctly; 4 have known response format mismatches (red_gain, blue_gain, color_temperature, version)
- These parser mismatches are library-side bugs — the camera responds to all commands

#### New PTZOptics Commands
- Anti-flicker mode control (`AntiFlickerMode`: Off, 50Hz, 60Hz) with `set_anti_flicker_mode()` on `ExposureControl`
- Preset recall speed control (`PresetRecallSpeed`: 1-24) with `set_preset_recall_speed()` on `PresetsControl`
- USB audio on/off control with `set_usb_audio()` on `StreamingControl`
- Focus toggle (AF/MF switch) with `focus_toggle()` on `FocusControl`
- Focus snap (one-push AF in manual mode) with `focus_snap()` on `FocusControl`

#### New Inquiry Commands
- Contrast inquiry (`81 09 04 A2 FF`) with `contrast()` on `InquiryControl` — returns `ContrastLevel` (#500)
- Luminance inquiry (`81 09 04 A1 FF`) with `luminance()` on `InquiryControl` — returns `LuminanceLevel` (#500)
- `ContrastInquiry` and `LuminanceInquiry` derive-macro structs with `last_nibble` parser (#500)
- `ImageAccessor::contrast()` and `ImageAccessor::luminance()` accessor methods (via `camera.image().contrast()`) (#500)
- Blocking API `contrast()` and `luminance()` methods on `BlockingClient` (#500)
- Camera simulator support for contrast (opcode `0xA2`) and luminance (opcode `0xA1`) inquiry responses (#500)
- Integration tests for contrast and luminance inquiries (#500)
- Flicker mode inquiry (`81 09 04 55 FF`) with `flicker_mode()` on `InquiryControl`
- `FlickerModeInquiry` struct with `ResponseParser` support

#### Gamma Curve Control (#499)
- `GammaCommand` — sets gamma curve via VISCA command `81 01 04 5B 0p FF` (p=0 Standard, 1-4 different gamma curves)
- `set_gamma(level: GammaLevel)` on `GammaControl` trait with full doc comments cross-referencing `GammaInquiryControl::gamma`
- Blocking API `set_gamma()` method on `BlockingClient`
- `SUPPORTS_GAMMA: bool` and `GAMMA_RANGE: Option<Range<u8>>` on `ImageProcessing` capability trait (defaults to unsupported)
- `validate_gamma()` on `ImageProcessingExt` for profile-aware validation
- `image::GAMMA_PREFIX` byte constant
- Gamma support enabled for PtzOpticsG2, PtzOpticsG3, PtzOptics30X, SonyFR7, SonyBRCH900, SonyEVIH100 (range 0-4)
- Completes the get/set pair: `GammaInquiryControl::gamma()` (inquiry) + `GammaControl::set_gamma()` (control)
- **Hardware-validated**: Gamma inquiry and set commands confirmed working on PTZOptics G2 (undocumented in official PTZOptics VISCA reference)

#### Hardware Control Tests
- New `tests/hardware_control_test.rs` for validating VISCA SET commands against a real PTZOptics G2 camera
- Round-trip tests for gamma, contrast, and luminance: read original value, set to a different value, verify readback, restore original
- Each test safely restores original camera settings after validation
- Tests are `#[ignore]` by default — run with `VISCA_CAMERA_IP=192.168.0.110 cargo test --test hardware_control_test -- --ignored --nocapture --test-threads=1`

#### Hardware Inquiry Test Additions
- Added gamma, contrast, and luminance to `hardware_inquiry_test.rs` individual and comprehensive tests
- All three inquiries pass on PTZOptics G2 (gamma=2, contrast=9, luminance=6 at time of testing)

#### Documentation: Image Processing Commands
- Added Section 8.4 "Image Processing Parameters" to unified VISCA reference covering Brightness, Luminance, Contrast, Gamma, and Sharpness
- Expanded Section 7 capability matrix with "Image Processing" row listing supported features per camera model
- Updated Section 9.1 (PTZOptics) and Section 9.4 (EVI-H100) with image processing capability details
- Added gamma command/inquiry to PTZOptics G2 command list with errata note #5 documenting undocumented-but-functional status
- Added Image Processing entries to Appendix A opcode table (Sharpness, Brightness, Luminance, Contrast, Gamma, NR)

#### Transport-Level Command Pacing (#496)
- New `MIN_COMMAND_SPACING` constant on `ProfileMetadata` trait, enforced at the scheduler layer for all sends (commands and inquiries)
- Prevents spurious `0x02 Syntax Error` responses and dropped completions on cameras with small internal command buffers
- PTZOptics G2/G3/30X: 100ms spacing; Sony FR7/BRC-H900: 35ms spacing; GenericVisca and others: 0ms (no artificial spacing)

#### Zoom Magnification Helpers (#495)
- `zoom_magnification_to_units` field on `Capabilities` struct — exposes profile's magnification-to-VISCA-units lookup table at runtime
- `max_optical_zoom()` — returns maximum optical magnification (e.g., 20.0 for a 20x camera)
- `max_combined_zoom()` — returns maximum magnification including digital zoom if available
- `zoom_units_to_magnification()` — convert VISCA position units to magnification ratio
- `magnification_to_zoom_units()` — convert magnification ratio to VISCA position units
- Enhanced `Capabilities::summary()` to display human-readable zoom values (e.g., "Optical Zoom: 20x (0x4000 units)")

#### Fine-Grained Capability Flags
- `has_focus_zone`, `has_af_sensitivity`, `has_focus_near_limit_inquiry`, `has_rgb_gain` fields on `Capabilities` struct
- `SUPPORTS_FOCUS_NEAR_LIMIT_INQUIRY` on `Focus` trait (default `true`; overridden to `false` for PTZOptics G2)
- `has_gamma` and `has_luminance` fields on `Capabilities` struct — wired from `SUPPORTS_GAMMA` and `SUPPORTS_LUMINANCE` profile traits

#### Wire-Level Debug Logging
- Trace-level logging at target `grafton_visca::wire` showing every TX and RX byte in hex format
- Enable with `RUST_LOG=grafton_visca::wire=trace`; zero overhead when disabled

#### Inquiry Registry Unification (#503, #504)
- New `define_inquiries!` declarative macro in `inquiry_registry.rs` replaces 4 independently-maintained copies of inquiry metadata
- Single source of truth generates `InquiryKind` (76 variants), `InquiryData` (76 variants), and `dispatch()` (76 match arms) from one definition table
- `generate_typed_impl()` proc-macro refactored from 72-arm string matching to attribute-driven (`typed_response`, `typed_field`, `typed_constructor`)
- All 10 manual `ViscaCommand+ResponseParser` impls converted to `#[derive(ViscaInquiry)]`
- Adding a new inquiry type now requires editing exactly one registry entry + one struct; unknown cases produce compile errors instead of silent no-ops
- Net reduction: ~2,100 lines removed

### Changed

#### Dependency Updates
- Updated 79 semver-compatible lockfile dependencies
- Removed unused `rand` dev-dependency

### Fixed

#### PTZOptics Luminance Profile Support
- PtzOpticsG2, PtzOpticsG3, PtzOptics30X profiles now correctly declare `SUPPORTS_LUMINANCE = true` and `LUMINANCE_RANGE = Some(0..15)` (previously defaulted to unsupported despite luminance being documented and hardware-validated)

#### Contrast/Luminance Response Decoder Format (#500)
- Contrast and luminance response decoders corrected from 1-byte direct parsing to proper 4-nibble `Nibbles::<4>` format with `last_nibble()` extraction
- Hardware-validated against a real PTZOptics G2 camera: contrast inquiry returns `90 50 00 00 00 09 FF`, luminance returns `90 50 00 00 00 06 FF`
- Removed "write-only" notes from `set_contrast` and `set_luminance` doc comments; added cross-references to the new inquiry methods
- Camera simulator contrast/luminance handlers were previously commented out — now fully implemented with `encode_position()` encoding
- Documentation errata note #3 in PTZOptics G2 command list resolved: confirmed `0p 0q` (2-nibble) parameter form and updated curated command list to match

#### Stale Inquiry Comments (#498)
- Fixed comments in `examples/inquiry_quickstart.rs` that incorrectly claimed PTZOptics cameras support only a "subset" of VISCA inquiries — they support the full set

#### Hardcoded `false` Values in `Capabilities::from_profile` (#498)
- `has_nd_filter`, `has_motion_sync`, `has_variable_speed`, `has_direct_menu_control`, and `supports_wake_on_lan` were all hardcoded to `false` — now correctly read from profile trait constants

#### Zoom Position Truncation (#494)
- **Critical:** `Zoom::Position` encoding no longer silently truncates values above `0x3FFF` — previously, any zoom value with bit 14 set was masked to zero (e.g., `0x4000` encoded as `0x0000`)
- Profile-aware zoom normalization now correctly maps to each camera's actual optical/digital zoom range instead of hardcoded global constants

#### PTZOptics G2/G3/30X Capability Range Corrections (hardware-validated)
- Gain range corrected from `0..9` to `0..8` (hardware max is 7; values above are silently clamped)
- Brightness (Bright Direct) range corrected to `0..18` (hardware max is 17)
- Sharpness range corrected to `0..16` (hardware accepts 0-15; PTZOptics docs say 0-11 but camera accepts full range)
- RG/BG tuning range corrected from `-7..8` to `-10..11`
- Added missing ColorTemperature WB mode and color temp range (2500–8000K)
- Added missing exposure compensation, RGB gain, and hue support declarations
- G2 `MAX_PRESETS` corrected from 89 to 127

#### Flip Inquiry Opcode Correction
- `ImageFlipInquiry` corrected from opcode `0x66` (`CAM_PictureFlipInq`, vertical-only boolean) to `0xA4` (`CAM_FlipInq`, combined bitfield)
- `FlipStateInquiry` corrected from undocumented opcode `0x65` to `0xA4`
- Previously, `0x66` returned `0x03` (flip OFF) which the flags parser misinterpreted as `{horizontal: true, vertical: true}`
- `0xA4` returns a `0x00`–`0x03` bitfield matching the `CAM_Flip` write command, ensuring consistent read/write behavior

#### Scheduler ACK-Timeout Retry (#497)
- Commands that timed out waiting for ACK now transition to `Queued` phase before retry, preventing late ACKs from matching timed-out commands and eliminating duplicate command sends
- Added phase guard in `get_ready_retries` as defense-in-depth to reject retries for commands not in `Queued` phase

#### `Error::kind()` Exhaustive Match (#501, #502)
- Replaced wildcard `_ => ErrorKind::Other` in `Error::kind()` with an exhaustive match covering all ~55 `Error` variants
- `TransportBusy` now maps to `Busy` (retryable with 50ms delay) instead of `Other` (non-retryable)
- `NoSocket` now maps to `BufferFull` (retryable with 200ms delay) instead of `Other`
- `CommandPending` now maps to `Busy`; `MaxRetriesExceeded` maps to `Timeout` with `is_retryable() = false`
- Adding a new `Error` variant without a `kind()` arm now causes a compile error

#### `execute()` Error Masking
- `ViscaClient::execute()` had wildcard match arms that silently returned `Ok(())` for non-Completion responses (`CmdAck`, `Unknown`)
- Now uses `Response::into_result()` which correctly maps `CmdAck` to `Err(CommandPending)` and `Unknown` to `Err(InvalidResponse)`
- Cache updates in `execute_updating_cache` now only occur after confirmed success

#### One-Push Focus Removed from PtzOpticsG2
- `SUPPORTS_ONE_PUSH_FOCUS` set to `false` for PtzOpticsG2 — the camera ACKs the one-push focus command (`81 01 04 18 01 FF`) but never sends a Completion response, causing a 30-second timeout

#### PtzOpticsG3/30X `SUPPORTS_OPERATION_COMPLETE` Fix
- `SUPPORTS_OPERATION_COMPLETE` now correctly set to `true` for PtzOpticsG3 and PtzOptics30X (same firmware family as G2), enabling event-driven movement detection

## [0.10.0] - 2025-12-22

### Breaking Changes

#### Movement-Wait API Consolidation (#468)
- `await_pan_tilt_idle`, `await_zoom_idle`, `await_focus_idle` consolidated into unified `AwaitConfig` pattern

#### Type-Safe CommandId (#467)
- Command IDs now use opaque `CommandId` newtype instead of raw `u8`

#### PanTiltLimitCorner Narrowed (#463)
- `PanTiltLimitCorner` now only represents the two valid corners (was previously over-general)

### Added

#### StateCache for Write-Only Properties (#451)
- New `StateCache` type for tracking write-only VISCA properties that cannot be queried
- Enables application-level state tracking without camera round-trips

#### TypeScript Export Support (#444)
- New `ts-rs` feature for generating TypeScript type definitions
- Complete exports for all command enums

#### Dynamic API Feature (#443)
- New `dyn-api` feature with object-safe camera traits
- Motion control trait with timeout/cancellation behavior documentation

#### Inquiry Rate-Limiting (#449)
- Optional inquiry rate-limiting with profile-aware spacing defaults
- Prevents overwhelming cameras with rapid inquiry sequences

#### Validated Inquiry Methods (#446)
- Added validated inquiry methods for sharpness and AF sensitivity
- Fixed MenuOpenClose and added dynamic_range inquiry

#### Bounded Command Queues (#464)
- Pending-command queue now bounded to prevent unbounded memory growth

### Fixed

#### Runtime Reliability
- SmolExecutor: Replace busy-polling with waker-driven timeouts
- BlockingRunner: Make deadline-driven to eliminate 10ms polling (#459)
- Runtime loop: Wake on all control channels (#442)
- Runtime loop: Exit gracefully on connection close

#### Memory Safety
- subscribe_completions() buffers now bounded (#462)
- Retry queue made lifecycle-aware to prevent stale retries (#460)
- 16-bit sequence correlation made collision-safe and allocation-free (#457)

#### Protocol Correctness
- ProtocolFramer: Resync on max-buffer overflow to prevent stalls (#465)
- Transport send failures: Preserve root cause + timeout semantics (#469)
- Transport send failures: Unify handling with SchedulerAction pipeline (#458)
- TCP/UDP endpoint normalization canonicalized (#461)

#### Camera-Specific Fixes
- PTZOptics: Route flip commands through combined 0xA4 register (#440)
- Decoders: Add missing SharpnessPosition decoder (#453)

#### Serial Transport
- Remove Arc<Mutex> to prevent self-deadlock in blocking transport

#### Diagnostics
- Add InquiryKind context to decoder errors and timeout warnings (#452)
- Improve inquiry timeout logging with elapsed time and duplicate tracking
- Remove dead code and add inflight count to inquiry tracing (#454)

#### API/Compile-Time
- Enforce compile-time mode selection
- Remove broken intra-doc links from CommandId
- Re-export CompletionEvent to fix rustdoc warnings
- Remove conditional RuntimeHandle doc link that broke no-feature builds

### Internal

#### Refactoring
- Eliminate panic-prone parameter encoding in visca_command! macro
- Narrow PanTiltLimitCorner to only two representable corners (#463)

#### Documentation
- Document connection sharing patterns for multi-client applications (#455)

#### Testing
- Add regression tests for runtime loop liveness fix (#442)

#### Chores
- Remove bindings/ directory (ts-rs auto-export handles downstream)
- Remove unused templates

## [0.9.0] - 2025-11-27

### Breaking Changes

#### Generic Zoom and Focus API (#102)

The zoom and focus APIs have been simplified by removing unit-specific method names in favor of generic methods that accept multiple input types via `TryInto` trait bounds.

**What Changed:**

- `zoom_absolute()` and `set_zoom_position()` → `set_zoom<T>()` in 0.9.0; this zoom API was later replaced by the profile-aware 1.0 direct zoom contract.
- `set_focus()` updated to accept generic types via `TryInto<FocusPosition>`
- `set_focus_near_limit()` updated to accept generic types
- `set_zoom_op()` and `set_focus_op()` async operation methods updated similarly

**Migration Guide:**

```rust
// Before (0.8.x)
camera.zoom_absolute(ZoomPosition::new(0x4000)?)?;
camera.set_zoom_position(0x4000)?;

// After the 1.0 zoom contract
camera.set_zoom(ZoomPosition::new(0x4000)?)?; // Raw VISCA position
camera.set_zoom_normalized(UnitInterval::new(0.5)?)?; // Optical normalized position

// Focus works similarly
camera.set_focus(Percentage(75.0))?;
camera.set_focus(FocusPosition::new(0x1000)?)?;
```

**Impact:**

- Cleaner, more intuitive API for setting zoom and focus
- Single method supports multiple unit types
- Compile-time type safety via `TryInto` bounds

#### Async Camera Timeout and Retry Configuration (#430)

Async cameras now properly use configured `TimeoutConfig` and `RetryConfig` values instead of silently ignoring them. This aligns async camera behavior with blocking cameras, where configuration is the single source of truth for runtime behavior.

**What Changed:**

1. **`Camera::set_timeout_config()` removed for async mode**: This method previously updated only a local field without affecting the running async runtime. Now, timeout and retry configuration must be set at construction time.

2. **New `Camera::new_async_with_config()` constructor**: Accepts explicit `TimeoutConfig` and `RetryConfig` parameters that are actually applied to the runtime.

3. **`CameraConfig` now passes configs to runtime**: `CameraConfig.timeouts` and `CameraConfig.retries` are now correctly wired into the async runtime at construction time.

4. **`CameraBuilder` gains `retry_config()` method**: Builder now allows setting both timeout and retry configuration for async cameras.

**Migration Guide:**

If you were calling `camera.set_timeout_config(...)` on async cameras:

```rust
// Before (0.8.x) - this didn't actually work!
let mut camera = Camera::<Async, P, _, _>::new_async(transport, executor).await?;
camera.set_timeout_config(custom_timeouts);

// After - use constructor with config or CameraConfig/CameraBuilder
let camera = Camera::<Async, P, _, _>::new_async_with_config(
    transport,
    executor,
    custom_timeouts,
    RetryConfig::default(),
).await?;

// Or use CameraConfig (recommended):
let session = CameraConfig::<PtzOpticsG2>::new()
    .timeouts(custom_timeouts)
    .retries(custom_retries)
    .open_async(runtime).await?;

// Or use CameraBuilder:
let camera = CameraBuilder::with_executor(executor)
    .timeout_config(custom_timeouts)
    .retry_config(custom_retries)
    .open_async::<PtzOpticsG2, _>(transport)
    .await?;
```

**Impact:**

- Async cameras now actually respect user-configured timeouts and retries
- Behavior is now consistent between blocking and async modes
- Configuration is type-driven and validated at construction time

### Added

#### Capability Flags for Picture Effects and Tally Lights

Fine-grained capability detection for picture effects and tally lights prevents cameras from advertising unsupported commands.

**New Capabilities:**

- `SUPPORTS_PICTURE_EFFECT` flag in `ImageProcessing` trait (default: false)
- `Tally` capability trait with `SUPPORTS_TALLY` constant
- `has_picture_effect` and `has_tally` fields in `Capabilities` discovery struct

**Profile Updates:**

- `PtzOpticsG2` explicitly sets both flags to `false`
- Sony professional cameras (`FR7`, `BRC-H900`) enable both capabilities

This prevents cameras from receiving syntax errors when the poller attempts to query `TallyStatus` or `PictureEffect` on cameras that don't support these commands.

### Fixed

#### TransportOptions Serde Representation

Changed `TransportOptions` enum to use serde's internally-tagged representation for better compatibility with TypeScript/JavaScript frontends.

**Before:**
```json
{"Tcp": {"address": "192.168.0.110:5678"}}
```

**After:**
```json
{"type": "TCP", "address": "192.168.0.110:5678"}
```

This matches common JSON API conventions and simplifies frontend integration.

### Internal

- Reduced inquiry matching verbosity: TRACE for detailed flow, DEBUG for interesting situations
- Simplified error logging: only log syntax errors (0x02) at ERROR level, not executable errors (0x41)
- Changed response decoding from DEBUG to TRACE level
- Use lazy evaluation for expensive hex formatting

## [0.8.0] - 2025-10-16

### 📋 What's New in 0.8.0 - Quick Overview

**TL;DR**: This release adds powerful ergonomic features, fixes protocol compliance issues, and eliminates the need for downstream wrapper code—all while maintaining backward compatibility for most use cases. **Most users can upgrade with minimal to no code changes.**

**Key Highlights:**
- ✨ **Optional Serialization**: Add `features = ["serde", "schemars"]` to serialize all types (eliminates ~150 lines of wrapper code)
- 🎯 **Better Ergonomics**: Direct f64 usage, built-in speed mapping, rich inquiry conversions, 26+ new convenience methods
- 🐛 **Protocol Fixes**: Corrected AWB sensitivity inquiry (was inverted), normalized tally APIs to baseline VISCA
- 🚀 **Performance**: Zero-allocation send path (2 allocations → 0 for standard commands)
- 🔧 **API Enhancements**: Type-safe operation handles, profile dispatch helpers, error context with retry intelligence
- 🛡️ **Type Safety**: Inquiry type fixes (red/blue tuning now correctly i8, new typed wrappers for gamma/noise reduction)

### ⚡ Do I Need to Migrate?

**Quick Decision Tree:**

1. **Are you using `auto_wb_sensitivity()` inquiry or `tally_status()` methods?**
   - → **YES**: Required changes (see Breaking Changes below)
   - → **NO**: Continue to #2

2. **Are you pattern-matching on `TransportHandle` or `ErrorKind`?**
   - → **YES**: Minor changes needed (add wildcard patterns)
   - → **NO**: Continue to #3

3. **Do you want to use new features (serialization, diagnostics, better ergonomics)?**
   - → **YES**: Opt-in via features and new APIs (see New Features below)
   - → **NO**: **You're done! No migration needed.**

### 🎯 Philosophy: Runtime-Agnostic Modernization & Protocol Correctness

This release focuses on eliminating downstream boilerplate, completing runtime-agnostic modernization, enhancing protocol correctness, and improving the ergonomics of camera control. The library now provides feature-gated serialization, intuitive unit conversions, comprehensive diagnostic utilities, uniform transport handling, and spec-validated protocol fixes—all without forcing users into a specific async runtime.

The central achievement is adding powerful ergonomic features that previously required custom downstream wrappers while ensuring strict VISCA specification compliance. The library now ships with feature-gated serialization, intuitive unit conversions, diagnostic utilities, uniform transport handling (including serial), enhanced error types, and spec-validated protocol corrections—all without forcing users into a specific async runtime.

### 🚀 Major Features & Improvements

#### Inquiry Type Safety Enhancements
Enhanced type safety for inquiry responses, preventing type confusion and ensuring correct value interpretation:

- **Red/Blue tuning inquiry type fixes**: Fixed type mismatches for `red_tuning()` and `blue_tuning()` inquiries from `u8` to `i8` to correctly represent -10 to +10 offset range. Updated all inquiry trait signatures, response decoders, blocking API, and accessor methods.
- **New type wrappers for image control**: Added `GammaLevel` (0-4 range) and `NoiseReductionLevel` (0-5 range) type wrappers to complement existing typed inquiry responses.
- **Consistent type safety across inquiries**: All tuning-related inquiry methods now return properly typed values that match the VISCA protocol semantics (gain offsets vs absolute values).

These improvements ensure that inquiry responses are type-safe throughout the API, eliminating potential bugs from incorrect type assumptions and providing better compile-time validation.

#### Protocol Correctness Fixes (#418)
Spec-validated VISCA protocol corrections ensure accurate camera control and telemetry:

- **Auto White Balance (AWB) Sensitivity inquiry fixed**: Corrected inverted mapping in inquiry decoder to match VISCA spec and command encoding (High=0x00, Normal=0x01, Low=0x02)
- **Tally APIs normalized to baseline VISCA**: Red and green tally inquiries now follow baseline VISCA specification; vendor-specific extensions properly documented
- **16-bit Zoom/PT position semantics codified**: ZoomPosition and PanTilt position types explicitly document 16-bit semantics per VISCA spec; profile-aware signed/unsigned coordinate handling maintained
- **Transaction model clarified**: Documentation and tests confirm inquiries do not ACK, commands follow ACK/Completion model with two-socket management

These fixes ensure accurate camera state reporting and proper protocol compliance across all VISCA-compatible cameras.

#### Serialization & Schema Support
All public value types now support optional serialization through feature-gated `serde` and `schemars` derives:

```toml
[dependencies]
grafton-visca = { version = "0.8", features = ["serde", "schemars"] }
```

With these features enabled, you can serialize/deserialize all value types directly and generate JSON schemas for API documentation, eliminating the need for downstream wrapper types.

**Dependency Update**: Upgraded `schemars` from 0.8 to 1.0 for compatibility with latest ecosystem tools.

#### Ergonomic Type Conversions
- **From<f64> for numeric types**: `Degrees`, `Normalized`, and other numeric types accept `f64` directly, eliminating manual casts
- **Published MIN/MAX constants**: All range types expose validation bounds (e.g., `PanSpeed::MIN`, `PanSpeed::MAX`)
- **Validated constructors**: All parameter types provide `new()` methods with clear error messages including valid ranges
- **Model-aware validation**: New `new_for_model()` constructors validate against specific camera capabilities

```rust
// Old (0.7.1): Manual casting
camera.pan_tilt_absolute(Degrees(45.0 as f32), Degrees(15.0 as f32), SpeedLevel::Fast)?;

// New (0.8.0): Natural f64 usage
camera.pan_tilt_absolute(Degrees(45.0), Degrees(15.0), SpeedLevel::Fast)?;

// Model-aware validation
let speed = PanSpeed::new_for_model(20, CameraVariant::PtzOpticsG2)?;
```

#### Inquiry Conversions
New `inquiry_conversions` module provides helpers for converting raw VISCA values to user-friendly formats:

```rust
use grafton_visca::{
    inquiry_conversions::{PanTiltPositionRaw, PanTiltPositionDeg, ZoomDomain},
    UnitInterval, ZoomPositionExt,
};

// Convert raw pan/tilt to degrees
let raw = PanTiltPositionRaw::new(1224, 648);
let deg = raw.as_degrees();  // ~85° pan, ~45° tilt

// Domain-aware zoom normalization
let zoom_pos = camera.inquiry().zoom_position().await?;
let optical_norm = zoom_pos.normalize_with_max(ZoomDomain::Optical, 0x4000, Some(0x7000))?;
let full_norm = zoom_pos.normalize_with_max(ZoomDomain::OpticalPlusDigital, 0x4000, Some(0x7000))?;

// Create zoom position from normalized value
let zoom = zoom_from_normalized(UnitInterval::new(0.5)?, ZoomDomain::Optical, 0x4000, Some(0x7000))?;
camera.set_zoom(zoom)?;
```

Types added:
- `PanTiltPositionRaw` / `PanTiltPositionDeg` - Raw and degree-based position representations
- `ZoomDomain` - Enum for Optical vs OpticalPlusDigital normalization
- `Normalized` - Type-safe wrapper for 0.0-1.0 values
- `ZoomPositionExt` trait - Domain-aware normalization methods

#### Coarse Speed Mapping
Canonical mapping from user-friendly speed levels to device-specific values:

```rust
use grafton_visca::types::Coarse;

// Old (0.7.1): Custom mapping tables in application code
let zoom_speed = match user_speed {
    UserSpeed::Slow => ZoomSpeed::new(2)?,
    UserSpeed::Medium => ZoomSpeed::new(4)?,
    UserSpeed::Fast => ZoomSpeed::new(6)?,
    // ...
};

// New (0.8.0): Built-in canonical mapping
let zoom_speed = ZoomSpeed::from_coarse(Coarse::Fast);  // → 6
let pan_speed = PanSpeed::from_coarse(Coarse::Medium);  // → 12
let tilt_speed = TiltSpeed::from_coarse(Coarse::Slow);  // → 5
```

`Coarse` is a type alias for `SpeedLevel` with five intuitive levels: Slowest, Slow, Medium, Fast, Fastest.

#### Color Temperature Control
Direct color temperature control for precise white balance adjustment:

```rust
// Set color temperature in Kelvin (2800K - 8000K range)
camera.color_temperature_direct(5600)?;  // Daylight

// Color temperature is now accessible via white balance inquiry
let temp_k = camera.color_temperature()?;
println!("Current color temperature: {}K", temp_k);
```

This provides fine-grained control over white balance beyond the standard presets (Indoor/Outdoor/OnePush), enabling precise color matching for professional workflows.

#### API Ergonomics & Runtime Polymorphism (#427)
Comprehensive API improvements to eliminate downstream boilerplate, delivering on the promise to reduce downstream code by ~600 lines while improving type safety, ergonomics, and API discoverability. These improvements directly address pain points discovered during real-world integration in downstream projects.

##### 1. Profile Dispatch & Runtime Polymorphism
Runtime profile selection without boilerplate dispatch logic:

```rust
use grafton_visca::camera::profiles::{ProfileId, ProfileGroup};

// Get profile group for runtime dispatch
let profile = ProfileId::PtzOpticsG2;
let group = profile.profile_group();  // → ProfileGroup::PtzOpticsG2

match group {
    ProfileGroup::GenericVisca => { /* ... */ }
    ProfileGroup::PtzOpticsG2 => { /* ... */ }
    ProfileGroup::SonyProfessional => { /* ... */ }
}
```

**What's New:**
- `ProfileId` enum with all camera models (PtzOpticsG2, SonyFr7, GenericVisca, etc.)
- `ProfileGroup` enum categorizing profiles into three groups
- `ProfileId::profile_group()` method for runtime dispatch
- Single source of truth for profile groupings

**Migration:**
```rust
// Old (0.7.x): Custom profile dispatch (218 lines of boilerplate)
pub trait ProfileGroup: Profile + Default + Send + Sync + 'static {
    fn matches(profile: ProfileId) -> bool;
}

impl ProfileGroup for GenericVisca {
    fn matches(profile: ProfileId) -> bool {
        matches!(profile, ProfileId::SonyFr7 | ProfileId::GenericVisca | ...)
    }
}

pub async fn dispatch_udp(profile: ProfileId, addr: &str, runtime: TokioRuntime)
    -> Result<Camera, Error>
{
    if GenericVisca::matches(profile) {
        let cam = Connect::open_udp_async::<GenericVisca, _>(addr, runtime).await?;
        Ok(Arc::new(cam))
    } else if PtzOpticsG2::matches(profile) {
        // ... repeat for each profile
    }
}

// New (0.8.0): Built-in profile dispatch
use grafton_visca::camera::profiles::ProfileGroup;

let group = profile.profile_group();
match group {
    ProfileGroup::GenericVisca => {
        Connect::open_udp_async::<GenericVisca, _>(addr, runtime).await?
    }
    ProfileGroup::PtzOpticsG2 => {
        Connect::open_udp_async::<PtzOpticsG2, _>(addr, runtime).await?
    }
    ProfileGroup::SonyProfessional => {
        Connect::open_udp_async::<SonyFR7, _>(addr, runtime).await?
    }
}
```

##### 2. Command Construction Ergonomics
Comprehensive trait methods eliminate manual command construction:

```rust
// Image processing operations
camera.set_image_flip(ImageFlipMode::Both).await?;
camera.enable_freeze().await?;
camera.disable_freeze().await?;
camera.set_contrast(ContrastLevel::new(5)?).await?;
camera.set_sharpness(SharpnessLevel::new(7)?).await?;
camera.set_luminance(LuminanceLevel::new(10)?).await?;
camera.set_saturation(SaturationLevel::new(8)?).await?;
camera.set_noise_reduction_2d(NoiseReduction2DLevel::new(3)?).await?;
camera.set_noise_reduction_3d(NoiseReduction3DLevel::new(2)?).await?;
camera.set_picture_effect(PictureEffectMode::Negative).await?;

// Color control operations
camera.set_color_temperature(5600).await?;
camera.set_red_gain(GainLevel::new(5)?).await?;
camera.set_blue_gain(GainLevel::new(6)?).await?;

// White balance operations
camera.set_white_balance_mode(WhiteBalanceMode::Auto).await?;
camera.set_awb_sensitivity(AutoWhiteBalanceSensitivity::High).await?;
camera.white_balance_one_push().await?;

// ND filter operations
camera.set_nd_filter_mode(NdFilterMode::Clear).await?;

// Tally light operations
camera.set_tally_red(true).await?;
camera.set_tally_green(false).await?;
```

**What's New:**
- 26+ new trait methods across control domains
- Consistent API across 22 control traits
- Mode-generic implementation (works for blocking and async)
- All commonly-used commands now have dedicated trait methods

**Migration:**
```rust
// Old (0.7.x): Manual command construction (26+ instances)
use grafton_visca::command::image::ImageFlipCombinedCommand;
let cmd = ImageFlipCombinedCommand::new(mode);
camera.execute(cmd).await?;

use grafton_visca::command::flip::ImageFreeze;
let cmd = ImageFreeze { on: enabled };
camera.execute(cmd).await?;

use grafton_visca::command::tally::{TallyRedOn, TallyRedOff};
if enabled {
    camera.execute(TallyRedOn::new()).await?
} else {
    camera.execute(TallyRedOff::new()).await?
}

// New (0.8.0): Direct trait methods
camera.set_image_flip(mode).await?;
camera.enable_freeze().await?;
camera.set_tally_red(enabled).await?;
```

##### 3. Enhanced Position Normalization
Convenient methods on value types for common conversions:

```rust
use grafton_visca::types::ZoomPosition;

// Zoom position normalization (built-in methods on the type)
let zoom_pos = camera.zoom_position().await?;

// Get normalized position in optical zoom range [0.0, 1.0]
let optical = zoom_pos.normalized_optical();  // Direct method!

// Get normalized position in combined range [0.0, 1.0]
let combined = zoom_pos.normalized_combined();  // Direct method!

// Get raw value
let raw = zoom_pos.value();

// Pan/tilt position conversions
let pt_pos = camera.pan_tilt_position().await?;
let (pan_deg, tilt_deg) = pt_pos.as_degrees();  // Direct conversion!
let (pan_raw, tilt_raw) = pt_pos.raw_values();
```

**What's New:**
- `normalized_optical()` and `normalized_combined()` methods on `ZoomPosition`
- `as_degrees()` method on `PanTiltPosition`
- `raw_values()` methods for direct access
- Extension traits available for advanced use cases

**Migration:**
```rust
// Old (0.7.x): Extension traits and intermediate types
use grafton_visca::inquiry_conversions::{ZoomDomain, ZoomPositionExt, PanTiltPositionRaw};

let pos = camera.zoom_position().await?;
let normalized = pos.normalize(ZoomDomain::Optical).0.into();  // Returns Normalized<f32>

let pos = camera.pan_tilt_position().await?;
let raw = PanTiltPositionRaw::from(pos);
let deg = raw.as_degrees();
let (pan_deg, tilt_deg) = (deg.pan.0.into(), deg.tilt.0.into());

// New (0.8.0): Direct methods on types
let pos = camera.zoom_position().await?;
let normalized = pos.normalized_optical();  // Direct f64

let pos = camera.pan_tilt_position().await?;
let (pan_deg, tilt_deg) = pos.as_degrees();  // Direct tuple
```

##### 4. Extended InFlight Operation Coverage
`_op` variants now available for all long-running operations:

```rust
use std::time::Duration;

// All major long-running operations now have _op variants:

// Pan/tilt operations
let handle = camera.pan_tilt_home_op().await?;
handle.await_completion(Duration::from_secs(30)).await?;

let handle = camera.pan_tilt_reset_op().await?;
handle.await_completion(Duration::from_secs(30)).await?;

let handle = camera.pan_tilt_absolute_op(pan, tilt, speed).await?;
handle.await_completion(Duration::from_secs(20)).await?;

// Preset operations
let handle = camera.preset_recall_op(PresetNumber::new(1)?).await?;
handle.await_completion(Duration::from_secs(60)).await?;

// Zoom operations
let handle = camera.zoom_absolute_op(position).await?;
handle.await_completion(Duration::from_secs(10)).await?;

// Focus operations
let handle = camera.set_focus_op(position).await?;
handle.await_completion(Duration::from_secs(5)).await?;
```

**What's New:**
- `pan_tilt_home_op()` - Returns `InFlight<PanTilt>`
- `pan_tilt_reset_op()` - Returns `InFlight<PanTilt>`
- `preset_recall_op()` - Returns `InFlight<Preset>`
- Plus existing: `pan_tilt_absolute_op()`, `zoom_absolute_op()`, `set_focus_op()`

**Migration:**
```rust
// Old (0.7.x): Manual timeout wrapping
tokio::time::timeout(
    Duration::from_secs(30),
    camera.pan_tilt_home()
).await??;

tokio::time::timeout(
    Duration::from_secs(60),
    camera.preset_recall(preset)
).await??;

// New (0.8.0): Typed InFlight handles
let handle = camera.pan_tilt_home_op().await?;
handle.await_completion(Duration::from_secs(30)).await?;

let handle = camera.preset_recall_op(preset).await?;
handle.await_completion(Duration::from_secs(60)).await?;
```

##### 5. Inquiry Availability Documentation
Clear documentation of write-only operations:

```rust
// Write-only operations are now clearly documented with **Note:** sections

/// Set contrast level.
///
/// **Note:** Contrast is write-only on most cameras. There is no corresponding
/// inquiry command to read back the current contrast level.
fn set_contrast(&self, level: ContrastLevel) -> Result<(), Error>;

/// Set sharpness level.
///
/// **Note:** The sharpness level itself is write-only on most cameras. While you can
/// query the sharpness mode (auto/manual) via [`InquiryControl::sharpness_mode`],
/// there is no inquiry to read back the specific sharpness level value.
fn set_sharpness(&self, level: SharpnessLevel) -> Result<(), Error>;

/// Set luminance (brightness) level.
///
/// **Note:** Luminance is write-only on most cameras. There is no corresponding
/// inquiry command to read back the current luminance level.
fn set_luminance(&self, level: LuminanceLevel) -> Result<(), Error>;

/// Set auto white balance sensitivity.
///
/// **Note:** AWB sensitivity is write-only. There is no corresponding inquiry
/// command to read back the current sensitivity setting.
fn set_awb_sensitivity(&self, sensitivity: AutoWhiteBalanceSensitivity) -> Result<(), Error>;
```

**What's New:**
- Consistent `**Note:**` documentation for all write-only operations
- Explains VISCA protocol limitations
- Suggests alternatives when available
- Prevents users from expecting unavailable inquiries

**Migration:**
```rust
// Old (0.7.x): Unclear inquiry availability, runtime errors
fn wb_get_awb_sensitivity(&self) -> Result<AutoWhiteBalanceSensitivity, Error> {
    Err(Error::FeatureNotSupported {
        feature: "AWB sensitivity inquiry"
    })
}

// New (0.8.0): Clear compile-time documentation
// Users know upfront that these are write-only operations
// No unexpected runtime errors from missing inquiries
```

##### 6. Profile Capabilities Metadata
Rich metadata for runtime introspection and validation:

```rust
use grafton_visca::capabilities::{ProfileMetadata, PanTilt, Zoom, Exposure};
use grafton_visca::camera::profiles::PtzOpticsG2;

// Profile metadata constants
assert_eq!(PtzOpticsG2::MODEL_NAME, "PtzOptics G2");
assert_eq!(PtzOpticsG2::DEFAULT_TCP_PORT, 5678);
assert_eq!(PtzOpticsG2::DEFAULT_UDP_PORT, 1259);
assert_eq!(PtzOpticsG2::ACK_TIMEOUT, Duration::from_millis(100));
assert_eq!(PtzOpticsG2::COMPLETION_TIMEOUT, Duration::from_millis(5000));

// Pan/tilt capabilities
assert_eq!(PtzOpticsG2::PAN_RANGE, -2448..2449);
assert_eq!(PtzOpticsG2::TILT_RANGE, -432..1297);
assert_eq!(PtzOpticsG2::MAX_PAN_SPEED, 24);
assert_eq!(PtzOpticsG2::MAX_TILT_SPEED, 20);

// Zoom capabilities
assert_eq!(PtzOpticsG2::OPTICAL_ZOOM_MAX, 0x4000);
assert_eq!(PtzOpticsG2::DIGITAL_ZOOM_MAX, Some(0x7000));

// Exposure capabilities
assert_eq!(PtzOpticsG2::IRIS_RANGE, 0x00..0x1D);
assert_eq!(PtzOpticsG2::GAIN_RANGE, 0..9);
assert_eq!(PtzOpticsG2::SUPPORTS_AUTO_EXPOSURE, true);
assert_eq!(PtzOpticsG2::SUPPORTS_BACKLIGHT_COMP, true);
assert_eq!(PtzOpticsG2::SUPPORTS_WDR, true);

// Compile-time capability markers
fn requires_nd_filter<P: NdFilter>(camera: &Camera<P>) {
    // Only profiles with ND filter support can call this
}
```

**What's New:**
- `ProfileMetadata` trait with rich constants
- Capability traits: `PanTilt`, `Zoom`, `Focus`, `Exposure`, `WhiteBalance`, `ImageProcessing`, `Presets`, `Power`, `MotionSync`, `NdFilter`
- Marker traits for compile-time checking: `HasAutoExposure`, `HasBacklightCompensation`, `HasWDR`, `HasAutoFocus`, `HasOnePushFocus`, etc.
- Parameter limits as const values (ranges, speed limits, conversion factors)

**Migration:**
```rust
// Old (0.7.x): Hard-coded limits in application code
const PTZ_OPTICS_PAN_MAX: i16 = 2448;
const PTZ_OPTICS_TILT_MAX: i16 = 1296;

// New (0.8.0): Use profile constants
use grafton_visca::camera::profiles::PtzOpticsG2;

if pan > PtzOpticsG2::PAN_RANGE.end {
    return Err(Error::OutOfRange { /* ... */ });
}
```

##### 7. Error Context Enhancement
Composable error context while preserving retry intelligence:

```rust
use grafton_visca::Error;

// Add context to errors
camera.power_on()
    .await
    .context("Failed to power on camera for preset recall")?;

// Retry intelligence preserved
match camera.send_command(cmd).await {
    Err(e) => {
        println!("Error: {}", e);  // Includes context
        println!("Retryable: {}", e.is_retryable());  // Still works!
        if let Some(delay) = e.suggested_retry_delay() {
            sleep(delay).await;
            // retry...
        }
    }
    Ok(_) => {}
}

// WithContext error variant
match error {
    Error::WithContext { context, source } => {
        println!("Context: {}", context);
        println!("Source: {}", source);
        // Retry intelligence delegated to source error
    }
    _ => {}
}
```

**What's New:**
- `with_context()` method on `Error` type
- `context()` method for Display types
- `WithContext` error variant that preserves inner error
- Retry intelligence (`is_retryable()`, `suggested_retry_delay()`) preserved through context chain

**Migration:**
```rust
// Old (0.7.x): Lost error context in complex flows
camera.power_on().await?;  // Generic error message

// New (0.8.0): Rich error context
camera.power_on()
    .await
    .context("Failed to power on camera for preset recall")?;

// Error message: "Failed to power on camera for preset recall: CommandTimeout"
```

**Benefits Summary:**
- **Profile Dispatch**: Eliminates ~218 lines of boilerplate
- **Command Ergonomics**: Reduces command construction by ~50%
- **Type Serialization**: Eliminates ~150 lines of type wrappers (covered in Serialization section)
- **Position Conversions**: Simpler, more discoverable API
- **InFlight Coverage**: Consistent async operation handling
- **Documentation**: Clear API contracts prevent surprises
- **Capabilities Metadata**: Better validation and introspection
- **Error Context**: Richer error messages without losing retry metadata

**Total Impact**: ~400+ lines of downstream boilerplate eliminated across all improvements.

#### Diagnostics & Health Checks
New `diagnostics` module provides tools for camera health monitoring:

```rust
use grafton_visca::diagnostics::Diagnostics;

// Probe camera for connectivity and latency
let report = camera.probe().await?;
if report.is_healthy() {
    println!("Camera responsive, RTT: {:?}", report.rtt);
}

// Simple ping check
if camera.ping().await? {
    println!("Camera is online");
}

// Measure average latency
let latency = camera.measure_latency(5).await?;
println!("Average RTT: {:?}", latency);
```

Types added:
- `ProbeReport` - Health check results with RTT and transport status
- `Diagnostics` trait - Methods for `probe()`, `ping()`, and `measure_latency()`
- **Prelude export**: `Diagnostics` trait now exported in prelude for easier access without explicit imports

#### Typed Operation Handles for Long-Running Commands
New `InFlight<C>` handles provide type-safe lifecycle management for camera operations:

```rust
use std::time::Duration;

// Start operation and get typed handle
let handle = camera.pan_tilt_absolute_op(
    Degrees(45.0),
    Degrees(15.0),
    SpeedLevel::Fast
).await?;

// Wait for completion (automatically selects correct waiter)
handle.await_completion(Duration::from_secs(5)).await?;

// Or cancel the operation (socket-safe, ID-based)
handle.cancel().await?;
```

**Key features:**
- **Socket-safe cancellation**: Cancel commands by ID without tracking sockets manually
- **Type-directed completion waits**: Compile-time selection of correct waiter (`await_pan_tilt_idle`, `await_zoom_idle`, etc.)
- **Zero-cost abstraction**: Uses ZST markers with no runtime overhead
- **Available `_op` variants**:
  - `pan_tilt_absolute_op()` / `pan_tilt_relative_op()` → `InFlight<PanTilt>`
  - `zoom_absolute_op()` → `InFlight<Zoom>`
  - `set_focus_op()` → `InFlight<Focus>`
  - `preset_recall_op()` → `InFlight<Preset>`

This eliminates common correctness pitfalls when managing long-running operations and removes the need for downstream wrappers to track command IDs and socket mappings.

**Note**: Available in async mode only (`#[cfg(feature = "mode-async")]`). Fire-and-forget methods remain unchanged for simple use cases.

#### Motion Control Enhancements
Convenient motion control improvements for better ergonomics:

```rust
// New stop_all_motion() method for single-call motion stopping
camera.stop_all_motion()?;  // Internally calls pan_tilt_stop()

// Available for all camera types through the MotionControl trait
// Clear documentation and consistent API across control methods
```

This provides a more intuitive API for emergency stops and motion control without needing to know which specific motion axis to stop.

#### Command Cancellation
Built-in support for canceling in-flight commands without application-level wrappers:

```rust
use grafton_visca::ViscaSocket;

// Start a command and get its ID for later cancellation
let (command_id, future) = camera.start_command_with_id(&zoom_cmd).await?;

// Cancel by command ID
camera.cancel(command_id).await?;
// The future will resolve with Err(Error::CommandCanceled)

// Or cancel all commands on a specific socket
camera.cancel_socket(ViscaSocket::S1).await?;
```

This provides first-class cancellation support for long-running operations like preset recalls or movements, enabling responsive UIs and timeout handling without runtime-specific wrappers.

#### Connection Timeout Enforcement (#417)
Async connectors now properly enforce `connect_timeout` and use non-blocking DNS resolution:

```rust
use grafton_visca::transport::TransportConfig;
use std::time::Duration;

let config = TransportConfig::default()
    .with_connect_timeout(Duration::from_millis(500));

// Old (0.7.1): connect_timeout was ignored in async, blocking DNS
// New (0.8.0): Timeout enforced, async DNS used
let transport = Transport::tcp()
    .address("192.168.0.110:5678")
    .config(config)
    .connect().await?;  // Times out after 500ms if unreachable
```

Changes per runtime:
- **Tokio**: Uses `tokio::time::timeout()` and `tokio::net::lookup_host()`
- **async-std**: Uses `async_std::future::timeout()` and `async_std::net::ToSocketAddrs`
- **smol**: Uses `async_io::Timer` with `futures_lite::future::race()` and `smol::unblock()` for DNS

#### Uniform Transport Support (#415)
Serial transport now integrated into `TransportHandle` enum, enabling uniform trait implementations:

```rust
// Old (0.7.1): Serial used separate type, preventing uniform trait implementations
pub enum TransportHandle<R: Runtime> {
    Udp(UdpTransport<R>),
    Tcp(TcpTransport<R>),
}

// New (0.8.0): All transports unified
pub enum TransportHandle<R: Runtime> {
    Udp(UdpTransport<R>),
    Tcp(TcpTransport<R>),
    #[cfg(feature = "transport-serial-*")]
    Serial(<R as RuntimeSerial>::SerialTransport),
}
```

This enables downstream libraries to implement traits uniformly across all transport types without trait coherence conflicts.

#### Enhanced Error Types (#414)
Richer error information with retry hints and improved ergonomics:

```rust
match camera.send_command(cmd).await {
    Err(e) => {
        println!("Error kind: {:?}", e.kind());
        if e.is_retryable() {
            if let Some(delay) = e.suggested_retry_delay() {
                sleep(delay).await;
                // retry...
            }
        }
    }
    Ok(_) => {}
}
```

**New capabilities:**
- **Clone implementation**: `Error` type now implements `Clone`, enabling better error handling patterns in multi-threaded contexts
- **ErrorKind** variants and methods provide machine-actionable error classification for robust retry logic
- Improved error propagation and composition in complex control flows
- Better compatibility with error handling libraries and patterns

This makes error handling more flexible, especially when errors need to be stored, passed across threads, or used in retry logic.

#### Cancel Command Error Handling Clarification
Improved error handling and documentation for command cancellation:

- **Clear error semantics**: Cancel command failures now properly distinguished from successful cancellations
- **Documentation**: Clarified that cancel commands may receive error responses when no command is in progress
- **Error handling patterns**: Examples show proper handling of "command not executable" errors for cancel operations

This helps developers write more robust cancellation logic without false positives from expected error conditions.

### 📊 Impact on Downstream Projects

The serialization improvements in 0.8.0 enable significant boilerplate reduction in downstream projects:

**Real-world example from visca-mcp:**
- **Wrapper type elimination**: Eliminated ~139 lines of wrapper types by using grafton-visca types directly
  - Removed `Normalized01` wrapper (~71 lines) - now uses `Normalized<f32>` directly with serde support
  - Removed `PresetId` wrapper (~68 lines) - now uses `PresetNumber` directly with serde support
- **Cleaner API**: No more manual serde implementations or bridge TryFrom implementations needed
- **Type safety**: Maintained compile-time validation while reducing code complexity
- **JSON schema generation**: Automatic schema generation for all parameter types via schemars feature

**Migration example:**
```rust
// Before (0.7.1): Custom wrapper types required
pub struct Normalized01(f32);
impl Serialize for Normalized01 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where S: Serializer {
        // ~20 lines of validation and serialization
    }
}
impl<'de> Deserialize<'de> for Normalized01 {
    // ~25 lines of deserialization
}
impl TryFrom<Normalized01> for Normalized<f32> {
    // ~15 lines of conversion
}
// Total: ~71 lines

// After (0.8.0): Direct usage with serde feature
use grafton_visca::units::Normalized;
// 1 line - full serialization, validation, and schema support included
```

This demonstrates the library's maturity as a foundational component that reduces, rather than increases, downstream complexity.

### 📝 API Changes & Migration Guide

#### Import Changes

Most user-facing APIs remain unchanged. The primary additions are new modules:

```rust
// New modules (0.8.0)
use grafton_visca::{
    inquiry_conversions::{Normalized, PanTiltPositionRaw, PanTiltPositionDeg, ZoomDomain},
    diagnostics::{Diagnostics, ProbeReport},
    types::Coarse,
    ViscaSocket,
};
```

#### Type Construction

```rust
// Old (0.7.1): Manual casting from f64
camera.pan_tilt_absolute(
    Degrees(45.0 as f32),
    Degrees(15.0 as f32),
    SpeedLevel::Fast
)?;

// New (0.8.0): Direct f64 usage
camera.pan_tilt_absolute(
    Degrees(45.0),
    Degrees(15.0),
    SpeedLevel::Fast
)?;

// New (0.8.0): Model-aware validation
let pan = PanPosition::new_for_model(2000, CameraVariant::PtzOpticsG2)?;
```

#### Speed Mapping

```rust
// Old (0.7.1): Custom mapping in application
fn map_to_zoom_speed(level: UISpeed) -> ZoomSpeed {
    match level {
        UISpeed::Slow => ZoomSpeed::new(2).unwrap(),
        UISpeed::Medium => ZoomSpeed::new(4).unwrap(),
        UISpeed::Fast => ZoomSpeed::new(6).unwrap(),
    }
}

// New (0.8.0): Use built-in Coarse mapping
let speed = ZoomSpeed::from_coarse(Coarse::Medium);  // → 4
```

#### Inquiry Result Handling

```rust
// Old (0.7.1): Manual conversion
let raw_pos = camera.inquiry().pan_tilt_position().await?;
let deg_pan = (raw_pos.pan as f32) * 170.0 / 2448.0;
let deg_tilt = /* complex asymmetric formula */;

// New (0.8.0): Built-in conversions
let raw_pos = camera.inquiry().pan_tilt_position().await?;
let deg_pos = raw_pos.as_degrees();
println!("Pan: {}°, Tilt: {}°", deg_pos.pan.0, deg_pos.tilt.0);

// Or with profile-specific adjustments
let deg_pos = raw_pos.as_degrees_with_profile(&profile);
```

#### Zoom Normalization

```rust
// Old (0.7.1): Manual normalization with hard-coded constants
let zoom_pos = camera.inquiry().zoom_position().await?;
let normalized_optical = (zoom_pos.value() as f32) / 0x4000 as f32;
let normalized_full = (zoom_pos.value() as f32) / 0x7000 as f32;

// New (0.8.0): Domain-aware normalization
use grafton_visca::ZoomPositionExt;

let zoom_pos = camera.inquiry().zoom_position().await?;
let optical_norm = zoom_pos.normalize_with_max(ZoomDomain::Optical, 0x4000, Some(0x7000))?;
let full_norm = zoom_pos.normalize_with_max(ZoomDomain::OpticalPlusDigital, 0x4000, Some(0x7000))?;

// Set zoom from normalized value
camera.set_zoom_normalized(UnitInterval::new(0.5)?).await?;
```

#### Health Checks

```rust
// Old (0.7.1): Custom probe using arbitrary inquiry
async fn check_camera(camera: &Camera) -> bool {
    tokio::time::timeout(
        Duration::from_millis(100),
        camera.inquiry().zoom_position()
    ).await.is_ok()
}

// New (0.8.0): Dedicated diagnostics
use grafton_visca::diagnostics::Diagnostics;

let report = camera.probe().await?;
if report.is_healthy() {
    println!("RTT: {:?}", report.rtt);
}
```

#### Color Temperature Control (New Feature)

```rust
// Old (0.7.1): Limited to preset white balance modes
camera.white_balance_indoor().await?;  // ~3200K
camera.white_balance_outdoor().await?; // ~5600K

// New (0.8.0): Direct Kelvin control for precise matching
camera.color_temperature_direct(4500).await?;  // Exact 4500K
camera.color_temperature_direct(6500).await?;  // D65 standard

// Query current color temperature
let temp_k = camera.color_temperature().await?;
println!("Current: {}K", temp_k);  // e.g., "Current: 4500K"
```

#### Typed Operation Handles (New Feature)

```rust
// Old (0.7.1): Manual tracking of command IDs and sockets for cancellation
let cmd_id = camera.send_command_with_id(&cmd).await?.0;
// ... later, need to track which socket the command is on
camera.cancel_socket(ViscaSocket::S1).await?;

// New (0.8.0): Type-safe operation handles (async mode only)
let handle = camera.pan_tilt_absolute_op(
    Degrees(45.0),
    Degrees(15.0),
    SpeedLevel::Fast
).await?;

// Socket-safe cancellation (runtime resolves socket automatically)
handle.cancel().await?;

// Type-directed completion wait
handle.await_completion(Duration::from_secs(5)).await?;

// Available for: pan_tilt_absolute_op, pan_tilt_relative_op,
// zoom_absolute_op, set_focus_op, preset_recall_op
```

#### Motion Control (New Feature)

```rust
// Old (0.7.1): Need to know which motion control to stop
camera.pan_tilt_stop().await?;
camera.zoom_stop().await?;
camera.focus_stop().await?;

// New (0.8.0): Single method for emergency stop
camera.stop_all_motion().await?;  // Stops all motion

// Still available for granular control
camera.pan_tilt_stop().await?;  // Stop only pan/tilt
```

#### Diagnostics (New Feature)

```rust
// Old (0.7.1): Custom health check implementations
async fn check_camera(camera: &Camera) -> bool {
    timeout(Duration::from_millis(100), camera.inquiry().power_state())
        .await
        .is_ok()
}

// New (0.8.0): Built-in diagnostics
use grafton_visca::diagnostics::Diagnostics;  // Now in prelude

// Quick ping check
if camera.ping().await? {
    println!("Camera online");
}

// Detailed health report
let report = camera.probe().await?;
if report.is_healthy() {
    println!("Camera healthy, RTT: {:?}", report.rtt);
}

// Measure average latency
let latency = camera.measure_latency(5).await?;
println!("Avg RTT: {:?}", latency);
```

#### Protocol Fixes Migration

```rust
// AWB Sensitivity Inquiry (Fixed in 0.8.0)
// Old (0.7.1): Returned inverted values
let sensitivity = camera.auto_wb_sensitivity().await?;
// High was reported as Low, Low as High ❌

// New (0.8.0): Returns correct values per VISCA spec
let sensitivity = camera.auto_wb_sensitivity().await?;
// High correctly reports as High, Low as Low ✓
assert_eq!(sensitivity, AutoWhiteBalanceSensitivity::High);

// Tally APIs (Normalized in 0.8.0)
// Old (0.7.1): Mixed baseline and vendor-specific APIs
camera.tally_status().await?;  // Vendor-specific ❌

// New (0.8.0): Baseline VISCA only in main API
camera.tally_red().await?;     // Baseline VISCA ✓
camera.tally_green().await?;   // FR7 extension ✓
// Vendor extensions available via feature flags/profiles
```

#### Serialization (New Feature)

```rust
// Enable in Cargo.toml
// grafton-visca = { version = "0.8", features = ["serde", "schemars"] }

use grafton_visca::types::PanSpeed;

// Serialize to JSON
let speed = PanSpeed::new(12)?;
let json = serde_json::to_string(&speed)?;
assert_eq!(json, "12");

// Deserialize from JSON
let speed: PanSpeed = serde_json::from_str("15")?;
assert_eq!(speed.value(), 15);

// Generate JSON schema with schemars
let schema = schemars::schema_for!(PanSpeed);
```

### 🔥 Breaking Changes (Action Required)

> **Note**: These are the ONLY breaking changes in 0.8.0. If you're not using these specific APIs, you can upgrade without any code changes.

#### Protocol Correctness Fixes (Behavioral)
These fixes correct protocol violations and may change observed behavior:

1. **AWB Sensitivity Inquiry**: Returns correct VISCA-spec values
   ```rust
   // Old (0.7.1): Inverted mapping
   let sens = camera.auto_wb_sensitivity()?;
   // High=0x00 was decoded as Low ❌

   // New (0.8.0): Correct mapping
   let sens = camera.auto_wb_sensitivity()?;
   // High=0x00 correctly decoded as High ✓
   ```
   **Impact**: If you were compensating for the inverted values in your code, remove the compensation.

2. **Tally API Normalization**: Vendor-specific inquiry removed from baseline API
   ```rust
   // Old (0.7.1): Non-standard inquiry available
   camera.tally_status()?;  // PTZOptics-specific

   // New (0.8.0): Baseline VISCA only
   camera.tally_red()?;     // Standard VISCA
   camera.tally_green()?;   // FR7 extension
   ```
   **Impact**: If using `tally_status()`, migrate to `tally_red()` and `tally_green()` for portable code.

#### Transport Handle (Minor)
If you were pattern matching on `TransportHandle`, add the new `Serial` variant:

```rust
// Old (0.7.1)
match transport {
    TransportHandle::Udp(t) => { /* ... */ }
    TransportHandle::Tcp(t) => { /* ... */ }
}

// New (0.8.0)
match transport {
    TransportHandle::Udp(t) => { /* ... */ }
    TransportHandle::Tcp(t) => { /* ... */ }
    #[cfg(any(feature = "transport-serial", feature = "transport-serial-tokio"))]
    TransportHandle::Serial(t) => { /* ... */ }
}
```

#### Error Matching (Minor)
`ErrorKind` is now `#[non_exhaustive]`, so wildcard patterns are required:

```rust
// Old (0.7.1): Could exhaustively match
match error.kind() {
    ErrorKind::Timeout => { /* ... */ }
    ErrorKind::Cancelled => { /* ... */ }
    // Could list all variants
}

// New (0.8.0): Must include wildcard
match error.kind() {
    ErrorKind::Timeout => { /* ... */ }
    ErrorKind::Cancelled => { /* ... */ }
    _ => { /* ... */ }  // Required
}
```

#### Import Organization (Minor)
Module imports have been reorganized for consistency:

```rust
// Some internal module structures changed
// Public API exports remain stable
// If using deep imports, verify import paths
```

### ✅ Quick Migration Checklist

**Follow these steps to upgrade from 0.7.1 to 0.8.0:**

#### Step 1: Update Dependencies (Required)
```toml
[dependencies]
# Update version
grafton-visca = "0.8"

# Optional: Enable new serialization features
grafton-visca = { version = "0.8", features = ["serde", "schemars"] }
```

#### Step 2: Fix Breaking Changes (If Applicable)

**Only if you use AWB sensitivity inquiry:**
```rust
// Old (0.7.1): Values were inverted
let sens = camera.auto_wb_sensitivity()?;
// If you had compensation logic, REMOVE it

// New (0.8.0): Values are correct
let sens = camera.auto_wb_sensitivity()?;
// Now works correctly without compensation
```

**Only if you use tally status methods:**
```rust
// Old (0.7.1): Vendor-specific
camera.tally_status()?;

// New (0.8.0): Baseline VISCA
camera.tally_red()?;     // Standard
camera.tally_green()?;   // FR7 extension
```

**Only if you pattern-match TransportHandle:**
```rust
// Add Serial variant to your match:
match transport {
    TransportHandle::Udp(t) => { /* ... */ }
    TransportHandle::Tcp(t) => { /* ... */ }
    #[cfg(feature = "transport-serial")]
    TransportHandle::Serial(t) => { /* ... */ }  // ADD THIS
}
```

**Only if you exhaustively match ErrorKind:**
```rust
// Add wildcard to your match:
match error.kind() {
    ErrorKind::Timeout => { /* ... */ }
    _ => { /* ... */ }  // ADD THIS (ErrorKind is now #[non_exhaustive])
}
```

#### Step 3: Test Your Application
```bash
# Run your tests
cargo test

# Run clippy to catch any issues
cargo clippy
```

#### Step 4: Adopt New Features (Optional)

**Enable serialization for your types:**
```toml
[dependencies]
grafton-visca = { version = "0.8", features = ["serde"] }
```

**Use new convenience methods:**
```rust
// Direct f64 usage (no more casts!)
camera.pan_tilt_absolute(Degrees(45.0), Degrees(15.0), SpeedLevel::Fast)?;

// Coarse speed mapping
let speed = ZoomSpeed::from_coarse(Coarse::Medium);

// Direct inquiry conversions
let pos = camera.pan_tilt_position()?;
let (pan_deg, tilt_deg) = pos.as_degrees();  // Built-in conversion!

// Diagnostics
use grafton_visca::diagnostics::Diagnostics;
let healthy = camera.ping().await?;
```

**Use profile dispatch (eliminates boilerplate):**
```rust
use grafton_visca::camera::profiles::ProfileGroup;

// Old (0.7.1): ~218 lines of custom dispatch code
// ...custom ProfileGroup trait and implementations...

// New (0.8.0): Built-in!
let group = profile_id.profile_group();
match group {
    ProfileGroup::GenericVisca => { /* ... */ }
    ProfileGroup::PtzOpticsG2 => { /* ... */ }
    ProfileGroup::SonyProfessional => { /* ... */ }
}
```

### 🔍 Real-World Migration Examples

These examples show actual code changes (or lack thereof) when migrating from 0.7.1 to 0.8.0:

#### Example 1: Basic Camera Control (NO CHANGES NEEDED ✅)

```rust
// This code works in BOTH 0.7.1 and 0.8.0 without changes!

use grafton_visca::{
    camera::{profiles::PtzOpticsG2, Connect},
    types::SpeedLevel,
    units::{Degrees, Normalized},
    Error,
};

fn main() -> Result<(), Error> {
    let camera = Connect::open_tcp_blocking::<PtzOpticsG2>("192.168.0.110")?;

    camera.pan_tilt_home()?;
    camera.zoom_absolute(Normalized(0.5))?;
    camera.preset_recall(PresetNumber::new(1)?)?;

    Ok(())
}
// ✅ Works in 0.7.1 and 0.8.0 identically
```

#### Example 2: Better Ergonomics in 0.8.0 (OPTIONAL IMPROVEMENTS 🎯)

```rust
// 0.7.1: Manual casting required
camera.pan_tilt_absolute(
    Degrees(45.0 as f32),  // 👈 Manual cast needed
    Degrees(15.0 as f32),  // 👈 Manual cast needed
    SpeedLevel::Fast
)?;

// 0.8.0: Direct f64 usage (still supports old code too!)
camera.pan_tilt_absolute(
    Degrees(45.0),  // ✨ No cast needed!
    Degrees(15.0),  // ✨ No cast needed!
    SpeedLevel::Fast
)?;
```

```rust
// 0.7.1: Custom speed mapping in your code
let zoom_speed = match user_pref {
    UserSpeed::Slow => ZoomSpeed::new(2)?,
    UserSpeed::Medium => ZoomSpeed::new(4)?,
    UserSpeed::Fast => ZoomSpeed::new(6)?,
};

// 0.8.0: Built-in canonical mapping
let zoom_speed = ZoomSpeed::from_coarse(Coarse::Medium);  // → 4
```

#### Example 3: Inquiry with Conversions (NEW BUILT-IN HELPERS 🚀)

```rust
// 0.7.1: Manual conversion math
let pos = camera.pan_tilt_position()?;
let pan_degrees = (pos.pan as f32) * 170.0 / 2448.0;
let tilt_degrees = /* complex asymmetric calculation */;

// 0.8.0: Built-in conversion methods
let pos = camera.pan_tilt_position()?;
let (pan_deg, tilt_deg) = pos.as_degrees();  // ✨ Direct conversion!
println!("Pan: {:.1}°, Tilt: {:.1}°", pan_deg.0, tilt_deg.0);
```

```rust
// 0.7.1: Manual normalization with constants
let zoom = camera.zoom_position()?;
let normalized = (zoom.value() as f32) / 0x4000 as f32;

// 0.8.0: Domain-aware normalization
let zoom = camera.zoom_position()?;
let optical_norm = zoom.normalized_optical();      // ✨ 0.0-1.0 in optical range
let combined_norm = zoom.normalized_combined();    // ✨ 0.0-1.0 in full range
```

#### Example 4: Serialization (NEW OPTIONAL FEATURE ✨)

```rust
// 0.7.1: Had to create wrapper types for serialization
#[derive(Serialize, Deserialize)]
pub struct CameraPosition {
    pan: f64,      // Custom wrapper
    tilt: f64,     // Custom wrapper
    zoom: f64,     // Custom wrapper
}

impl From<ViscaPosition> for CameraPosition {
    fn from(pos: ViscaPosition) -> Self {
        // ~50 lines of conversion code...
    }
}

// 0.8.0: Direct serialization with serde feature
use grafton_visca::types::{PanPosition, TiltPosition, ZoomPosition};

#[derive(Serialize, Deserialize)]  // ✨ Works directly!
pub struct CameraPosition {
    pan: PanPosition,     // Serializes directly
    tilt: TiltPosition,   // Serializes directly
    zoom: ZoomPosition,   // Serializes directly
}
// No conversion code needed!
```

#### Example 5: Error Handling (IMPROVED IN 0.8.0 🛡️)

```rust
// 0.7.1: Basic error handling
camera.power_on()?;  // Generic error message

// 0.8.0: Rich error context (new feature)
camera.power_on()
    .context("Failed to power on camera for recording session")?;
// Error: "Failed to power on camera for recording session: CommandTimeout"

// Retry intelligence still preserved!
match result {
    Err(e) if e.is_retryable() => {
        sleep(e.suggested_retry_delay());
        retry()?;
    }
    _ => {}
}
```

#### Example 6: Async Mode (ENHANCED IN 0.8.0 ⚡)

```rust
// 0.7.1: Basic async operations
#[tokio::main]
async fn main() -> Result<(), Error> {
    use grafton_visca::runtime::TokioRuntime;

    let runtime = TokioRuntime::from_current()?;
    let camera = Connect::open_tcp_async::<PtzOpticsG2, _>(
        "192.168.0.110",
        runtime
    ).await?;

    camera.power().on().await?;
    camera.zoom().tele().await?;

    Ok(())
}
// ✅ Still works the same in 0.8.0!

// 0.8.0: NEW - Typed operation handles for better control
let handle = camera.pan_tilt_absolute_op(
    Degrees(45.0),
    Degrees(15.0),
    SpeedLevel::Fast
).await?;

// Can cancel with type safety
handle.cancel().await?;

// Or wait for completion
handle.await_completion(Duration::from_secs(5)).await?;
```

### 🎓 Detailed Migration Strategy

**To adopt new features:**

1. **Opt into serialization**:
   ```toml
   grafton-visca = { version = "0.8", features = ["serde", "schemars"] }
   ```

2. **Update protocol-dependent code**:
   - Verify AWB sensitivity inquiry handling (fix removes value inversion)
   - Replace `tally_status()` with `tally_red()` and `tally_green()` for VISCA compliance
   - Review any code that pattern matches on `TransportHandle`

3. **Adopt new convenience features**:
   - Replace custom conversion code with built-in helpers from `inquiry_conversions`
   - Replace custom speed mapping with `Coarse` and `from_coarse()` methods
   - Replace custom health checks with the `Diagnostics` trait (now in prelude)
   - Use `stop_all_motion()` for emergency stops instead of multiple stop calls
   - Use `_op` variants for type-safe operation lifecycle management (async mode only)

4. **Improve code ergonomics**:
   - Remove f32 casts when constructing `Degrees` and similar types (now accepts f64 directly)
   - Use `color_temperature_direct()` for precise white balance control
   - Leverage `Error::clone()` in multi-threaded error handling

5. **Enable serial transport** (if needed):
   ```toml
   # Blocking mode
   grafton-visca = { version = "0.8", features = ["transport-serial"] }

   # Async with Tokio
   grafton-visca = { version = "0.8", features = ["transport-serial-tokio"] }
   ```

6. **Use built-in cancellation** via `start_command_with_id()` and `cancel()` for long-running operations

### 📚 Technical Improvements

- **Runtime-agnostic modernization complete** (#416): Full async runtime support for tokio, async-std, and smol with runtime-neutral abstractions
- **Typed operation handles** (#425): Zero-cost `InFlight<C>` handles for socket-safe cancellation and type-directed completion waits
- **Protocol correctness validated** (#418): All protocol implementations verified against VISCA specification with comprehensive test coverage
- **Uniform transport architecture** (#415): Serial transport integrated into `TransportHandle` for consistent trait implementations across all transport types
- **Connection timeout enforcement** (#417): Async connectors properly enforce `connect_timeout` with non-blocking DNS resolution across all runtimes
- **Zero-cost abstractions**: Type-safe wrappers with no runtime overhead; ZST markers for operation categories
- **Consistent validation**: All types expose MIN/MAX constants and validated constructors
- **Non-exhaustive enums**: Future-proof API with `#[non_exhaustive]` on key enums
- **Enhanced error ergonomics**: `Error` type now implements `Clone` for better composability (#414)
- **Comprehensive testing**: Golden vectors for conversions, domain normalization, protocol correctness, and edge cases
- **Improved documentation**: All new types include examples and usage notes; examples updated to demonstrate 0.8.0 features
- **Import organization**: Standardized import structure and removed extraneous whitespace for consistency
- **Dependency updates**: Upgraded schemars to 1.0 for ecosystem compatibility

### Performance

#### Zero-Allocation Send Path (#421)
Eliminated all heap allocations in the hot send path for VISCA commands, achieving true zero-cost abstractions:

**Changes:**
- **Inline command storage**: Replaced `PreparedCommand` with `EncodedCommand` using `SmallVec<[u8; 24]>` for stack-allocated command bytes (heap-free for 99%+ of commands)
- **In-place framing**: Added `Envelope::frame_into()` method that writes directly into a reusable buffer, replacing `frame_bytes()` that returned owned `Bytes`
- **Reusable send buffer**: Runtime loops now allocate a single send buffer once at startup and reuse it across all send operations

**Impact:**
- **Before**: 2 heap allocations per command (encode + frame) + 1 extra copy
- **After**: 0 heap allocations for commands ≤24 bytes (covers all standard VISCA commands)
- Applies to all send paths: normal commands, retries, and cancel operations

**Breaking changes:**
- `PreparedCommand` renamed to `EncodedCommand` (type alias provided for migration)
- `PreparedCommand::payload` changed from `Bytes` to `SmallVec<[u8; 24]>` (internal field, not public API)
- Added `EncodedCommand::as_slice()` method for zero-copy access to encoded bytes
- `Envelope::frame_bytes()` and `Envelope::frame_bytes_with_meta()` deprecated in favor of `frame_into()`

**Migration:**
```rust
// Old (deprecated):
let payload = cmd.to_bytes(camera_id)?;
let framed = envelope.frame_bytes(&payload, kind);
transport.send(&framed).await?;

// New (zero-allocation):
let mut send_buf = BytesMut::with_capacity(buffer_size);
let encoded = EncodedCommand::new(cmd, camera_id)?;
envelope.frame_into(encoded.as_slice(), kind, &mut send_buf);
transport.send(&send_buf[..]).await?;
```

### 🔮 Future Direction

Version 0.8.0 represents a major API evolution before 1.0. The focus has shifted from architectural changes to stability, robustness, and ergonomics. The runtime-agnostic foundation is complete, serialization support is in place, and the API surface is clean and minimal. Upcoming releases will focus on:

- Stability and bug fixes toward 1.0

## [0.7.1] - 2025-10-10

### Added
- Serial transport support with `TransportHandle::Serial` variant for uniform trait implementation
- Warning messages for unsupported hardware configurations

### Changed
- Improved `Error` type with `Clone` implementation for better error handling
- Enhanced runtime-agnostic spawn background abstraction with `spawn_with_detach` function
- Standardized import organization and code formatting across the codebase
- Improved layout consistency

### Fixed
- Runtime-agnostic background task spawning now properly handles detached tasks

## [0.7.0] - 2025-09-18

This release represents a complete architectural transformation of the library, fundamentally reimagining how VISCA camera control should work in Rust. After hundreds of iterations and refinements since 0.6.0, we've achieved a design that prioritizes simplicity, type safety, and zero-cost abstractions.

### 🎯 Philosophy: Camera-First API Design

The central breakthrough in 0.7.0 is the **camera-first** approach. Instead of exposing protocol details, transport layers, or complex builders, the API now starts with what matters: the camera itself. This seemingly simple change cascades through the entire architecture, eliminating complexity at every level.

```rust
// The entire connection story in one line
let mut camera = Connect::open_tcp_blocking::<PtzOpticsG2>("192.168.0.110")?;

// Direct, intuitive control
camera.power_on()?;
camera.zoom_in()?;
camera.pan_tilt_home()?;
```

### 🔧 Core Architectural Changes

#### Unified Type System
- Single `Camera<Profile>` type replaces complex generic hierarchies
- `CameraSession` provides the actual connection and communication
- Profile system enables compile-time validation without runtime overhead
- Transport details completely hidden from public API

#### Zero-Allocation Command Pipeline
- Commands encoded directly into fixed-size arrays
- No heap allocations in the hot path
- Compile-time size calculation for all VISCA messages
- Protocol framing happens at the last possible moment

#### Runtime-Agnostic Architecture
- Blocking is the baseline no-async build; async mode is selected with `mode-async`
- No runtime required for blocking mode
- Multiple async runtimes supported (tokio, async-std, smol) with automatic selection
- Executor abstraction allows runtime switching without code changes

#### Type-State Session Management
- `CameraSession` uses type states (Open/Closed) to prevent use-after-close bugs
- RAII pattern ensures proper resource cleanup
- Connection lifecycle managed automatically
- Compile-time guarantees for session validity

### 📝 API Surface Consolidation

The public API has been dramatically simplified while maintaining full VISCA protocol support:

#### Before (0.6.0)
- Multiple client types (`Client`, `AsyncClient`, `ViscaClient`)
- Exposed transport traits and implementations
- Complex builder patterns with many configuration options
- Protocol details leaked into user code

#### After (0.7.0)
- Single `Camera` type with profile parameter
- One-line connection methods via `Connect` trait
- Transport and protocol completely abstracted
- Clean separation between camera control and infrastructure

### 🚀 Major Features & Improvements

#### Connection Simplicity (#403, #404)
- `Connect` trait provides simple `open_tcp_*` and `open_udp_*` methods
- Auto-detection of VISCA protocol variant (Sony vs Generic)
- IPv6 support with automatic address normalization (#402)
- DNS resolution handled transparently

#### Command Architecture (#400, #405)
- Exact-size VISCA encoding with zero allocations
- Compile-time protocol envelope construction
- Sony IP sequence number allocation fused into framing
- Separate inquiry pipeline to prevent head-of-line blocking (#393)

#### Profile System Enhancement
- Camera profiles now define all model-specific constants
- Compile-time validation of parameters against camera capabilities
- Automatic unit conversions based on camera model
- Profile-aware timeout configurations

#### Unified Scheduler (#392)
- Deadline-driven scheduler replaces fixed tick loop
- Commands and inquiries share same scheduling infrastructure
- Automatic retry handling with exponential backoff
- Per-category timeout configuration

### 🔄 Breaking Changes from 0.6.0

Due to the complete architectural overhaul, this release includes extensive breaking changes. Rather than listing each change individually (there are hundreds), here's how to think about migrating:

#### Connection & Setup
```rust
// Old (0.6.0)
let transport = TcpTransport::new("192.168.0.110:52381")?;
let camera = CameraBuilder::new()
    .with_transport(transport)
    .profile::<PtzOpticsG2>()
    .build()?;

// New (0.7.0)
let mut camera = Connect::open_tcp_blocking::<PtzOpticsG2>("192.168.0.110")?;
```

#### Feature Flags
```rust
// Old: Complex feature matrix
[features]
default = ["async", "tokio", "tcp", "udp"]

// New: Simple mode selection
[features]
default = []  # blocking baseline; enable async/runtime features for async builds
```

#### API Access
```rust
// Old: Traits scattered across modules
use grafton_visca::{ViscaZoomExt, ViscaPanTiltExt, ViscaFocusExt};

// New: Everything through Camera methods
use grafton_visca::{Camera, camera::profiles::PtzOpticsG2, camera::Connect};
// All methods available directly on camera instance
```

#### Command Execution
```rust
// Old: Complex command building
let cmd = ZoomCommand::Direct(ZoomPosition::new(0x4000)?);
camera.send(&cmd)?;

// New: Direct methods
camera.zoom_to(0x4000)?;
// Or with units
camera.zoom_to(Normalized::new(0.5)?)?;
```

### 🎓 Migration Strategy

Given the extensive changes, we recommend:

1. **Start Fresh**: Rather than trying to update existing code incrementally, consider rewriting camera control logic using the new API
2. **Use Examples**: The examples in `/examples` demonstrate all common patterns
3. **Leverage Type Safety**: Let the compiler guide you - most old patterns simply won't compile
4. **Simplify**: The new API requires significantly less code - embrace the simplicity

### 📚 Technical Improvements

- **Macro System** (#397, #399): Complete consolidation of internal macros, cleaner organization
- **Naming Consistency** (#396, #398): All types and methods follow consistent naming patterns
- **Protocol Correctness** (#389, #395): Strict VISCA compliance with proper terminator handling
- **Test Infrastructure** (#394): Deterministic executor for reliable async testing
- **Transport Unification** (#381, #387): Blocking and async transports share core logic
- **Error Handling** (#382): Consistent error semantics across all transport types

### 🔮 Future Direction

This release establishes a stable foundation for the 1.0 release. The camera-first API design, combined with zero-cost abstractions and compile-time safety, provides the ideal balance of simplicity and power for VISCA camera control in Rust.

## [0.6.1] - 2025-01-12

### Internal
- Pre-release version with initial architectural improvements
- Foundation for v0.7.0 release

## [0.6.0] - 2025-01-07

### Added

#### 🛡️ Type-Safe VISCA Terminator Pattern (#203)
- Implemented type-state pattern for VISCA terminator safety
- Added `CommandBuilder` for safe command construction with automatic terminator handling
- Consolidated all command constants to use `VISCA_TERMINATOR` constant
- Prevents protocol violations at compile time

#### ⏱️ Timeout System Enhancements (#202, #204)
- Moved timeout categories to type system constants
- Profile-specific timeout configurations for different camera models
- Compile-time timeout validation

#### 🎯 Event-Driven Movement Detection
- New event-driven system for camera movement detection
- Eliminates polling delays in movement completion detection
- More responsive and efficient movement tracking

#### 🔧 Code Quality Improvements (#193)
- Resolved all Clippy warnings including uninlined format args
- Fixed async feature compilation without tokio
- Eliminated sleep anti-patterns in examples (#191)
- Improved code formatting and documentation

### Fixed
- Corrected README path for crates.io publishing
- Fixed Clippy warnings for async feature without tokio dependency
- Resolved all CI workflow quality check failures

### Internal
- Applied comprehensive code formatting improvements
- Enhanced test coverage for new type-safe patterns
- Improved example code quality and best practices

## [0.5.0] - 2025-01-06

### Breaking Changes

#### 🔥 New CameraBuilder API (Issue #185)
- **BREAKING**: Removed all `connect_*` functions (`connect_tcp`, `connect_udp`, `connect_tokio_tcp`, `connect_tokio_udp`)
- **NEW**: Introduced `CameraBuilder` for a cleaner, more idiomatic API:
  ```rust
  // Before (removed):
  let camera = Camera::<PTZOpticsG2, _>::connect_tcp("192.168.0.110")?;

  // After (new):
  let camera = CameraBuilder::tcp("192.168.0.110")
      .profile::<PTZOpticsG2>()
      .build()?;
  ```
- Benefits of the new API:
  - Runtime parameters (address, protocol) come first
  - Compile-time profile selection comes second
  - Single entry point (`CameraBuilder`) for all transport types
  - More extensible for future transport options

### Changed
- Updated all examples to use the new `CameraBuilder` API
- Updated README and documentation with new builder pattern examples

## [0.4.0] - 2024-12-27

This release represents a major evolution of the library from a low-level VISCA protocol implementation to a high-level camera control solution with a unified, ergonomic API.

### Changed

#### 📝 Documentation Updates
- Toned down overstated claims in README to better reflect development status
- Added development status warning to README
- Adjusted feature claims to be more accurate and modest
- Clarified that test coverage is being expanded rather than complete
- Removed performance optimization claims pending benchmarking

### Added

#### 🎯 Unified Client Architecture
- New unified `Client` that works seamlessly in both sync and async contexts
- Thread-safe and `Clone`able client - share it freely across your application
- Automatic context detection - the client adapts to your code style
- Connection pooling built-in
- Automatic reconnection with configurable retry strategies
- Camera model configuration via `Client::builder()` for automatic command validation

#### 🔄 Resilience Features
- `ReconnectingTransport` with exponential backoff and configurable retries
- `ConnectionPool` for managing multiple cameras efficiently
- Health check system with automatic recovery
- Detailed error types that indicate retry-ability

#### 🎮 Camera Model Validation
- Optional camera model configuration to prevent invalid commands before sending
- Model-specific validation for zoom ranges (20X vs 30X cameras)
- Model-specific validation for pan/tilt absolute positions
- New `ModelValidation` error type for clear validation failure messages
- Maintains backward compatibility - validation is opt-in via `Client::builder()`
- Timeout management with per-command category timeouts

#### 🎨 High-Level Extension Traits
- `ViscaPowerExt`, `ViscaZoomExt`, `ViscaFocusExt`, etc. for domain-specific operations
- `PTZBuilder` for complex camera movements with intuitive units:
  - Degrees for pan/tilt (`pan_to_degrees(45.0)`)
  - Magnification for zoom (`zoom_to_magnification(10.0)`)
  - Percentages for positioning (`set_pan_tilt_percentage(0.5, -0.25)`)
- White balance fine-tuning methods (`white_balance_red_tuning()`, `white_balance_blue_tuning()`)
- Anti-flicker control (`set_anti_flicker()`)
- Sequential and concurrent command execution modes

#### 🚦 Enhanced Error Handling
- Specific error types for different failure modes
- `is_retryable()` method on errors
- `suggested_retry_delay()` for intelligent retry logic
- Context-aware errors with parameter ranges
- Removed `#[non_exhaustive]` for exhaustive error matching

#### 📚 Developer Experience
- Comprehensive prelude module (`use grafton_visca::prelude::*`)
- 30+ real-world examples demonstrating common use cases
- Complete API documentation with examples
- Zero clippy warnings (even on pedantic level)
- Simplified feature flags - just works out of the box

#### 🔧 Procedural Macros (grafton-visca-macros)
- Implemented `#[visca_command_variants]` for generating multiple method variants accepting different input types (raw values, typed wrappers, percentages, etc.)
- Implemented `#[visca_inquiry]` for automatic response parsing based on command type
- Added `#[visca_position_command]` for position-based commands with automatic validation and unit conversions (degrees, normalized values)
- Added `#[visca_speed_command]` for speed-based commands with SpeedLevel enum support
- Added `#[visca_bounded_command]` for bounded value commands with percentage variants and named level enums

### Changed

#### **BREAKING**: Complete API Overhaul
- **Core Type Renames** (cleaner, more idiomatic):
  - `ViscaClient` → `Client`
  - `ViscaError` → `Error`
  - `ViscaSession` → `Session`
  - `ViscaResponse` → `Response`
  - `ViscaCommand` → `Command` trait
  - `ViscaTransport` → `ViscaProtocol` struct

- **Command Naming Improvements**:
  - **Zoom**: `Tele/Wide` terminology → `ZoomIn/ZoomOut` throughout
    - `ZoomCommand::TeleStandard` → `ZoomCommand::ZoomInStandard`
    - `ZoomCommand::WideStandard` → `ZoomCommand::ZoomOutStandard`
    - Extension methods: `zoom_in_variable()` → `zoom_in_speed()`
  - **Focus**: Added clarity with prefixes
    - `FarStandard` → `FocusFarStandard`
    - `AFSensitivity` → `AutoFocusSensitivity`
  - **Presets**: Aligned with VISCA specification
    - `save_preset()` → `set_preset()`
    - `goto_preset()` → `recall_preset()`
  - **White Balance**: Simplified method names
    - `set_color_temperature_direct()` → `set_color_temperature()`

- **Transport Layer Evolution**:
  - Async-first design with blocking adapters
  - Unified transport abstraction across TCP/UDP
  - Built-in connection pooling and reconnection (no more feature flags)

- **Feature Flag Simplification**:
  - Removed complex feature matrix
  - Default is blocking client
  - Single `async` feature for async runtime
  - Connection pooling and reconnection are now standard

### Removed
- All deprecated type aliases from previous versions
- Duplicate convenience methods that didn't match VISCA spec
- Old split client implementations (`ViscaClient` vs `AsyncViscaClient`)
- Complex feature flag requirements for basic functionality
- Direct `power_on()`/`power_off()` methods (use `PowerCommand` instead)
- Orphaned async extension files from earlier refactoring

### Internal
- **Macro Consolidation** (Issue #201): Consolidated all macros into a single module hierarchy at `src/macros/` with clear separation between public API macros, internal implementation macros, and test utilities. Removed `#[macro_export]` from internal macros to prevent namespace pollution.

### Fixed
- Thread safety issues - client is now truly thread-safe without `RefCell`
- Feature gating problems with `no-default-features` builds
- All clippy warnings including pedantic lints
- Protocol edge cases in response handling
- Missing functionality in unified client (`try_send()`, `send_with_timeout()`)
- Example files now have proper feature requirements

### Performance Improvements
- Const functions used where possible
- Reduced allocations in command building
- More efficient response parsing
- Better memory usage patterns

## Migration Guide from v0.3.0

### Step 1: Update Your Cargo.toml
```toml
# Old
[dependencies]
grafton-visca = { version = "0.3", features = ["async", "sync", "reconnect", "pool"] }

# New - Blocking by default
grafton-visca = "0.4"

# OR for async
grafton-visca = { version = "0.4", default-features = false, features = ["async"] }
```

### Step 2: Update Imports
```rust
// Old
use grafton_visca::{ViscaClient, ViscaError, ViscaResponse, ViscaSession};
use grafton_visca::command::ViscaCommand;

// New
use grafton_visca::{Client, Error, Response, Session};
use grafton_visca::command::Command;

// Or use the prelude for common imports
use grafton_visca::prelude::*;
```

### Step 3: Update Client Creation
```rust
// Old - had to choose between sync and async
let client = ViscaClient::new(transport);
let client = AsyncViscaClient::new(async_transport);

// New - unified client works everywhere
let client = Client::connect_tcp("192.168.0.110")?;
// Use the same client in both sync and async code!
```

### Step 4: Update Method Calls
```rust
// Old power control
client.power_on()?;
client.power_off()?;

// New - use PowerCommand directly
use grafton_visca::command::{PowerCommand, power::Power};
client.send(&PowerCommand::new(Power::On))?;
client.send(&PowerCommand::new(Power::Standby))?;

// Or use extension trait
use grafton_visca::ViscaPowerExt;
client.set_power(Power::On)?;

// Old zoom methods (removed)
client.zoom_in()?;
client.zoom_out()?;

// New - use extension trait methods
use grafton_visca::ViscaZoomExt;
client.zoom_in()?;  // Standard speed
client.zoom_in_speed(Some(ZoomSpeed::new(5)?))?;  // Variable speed

// Old preset names
client.save_preset(1)?;
client.goto_preset(1)?;

// New - matches VISCA specification
client.set_preset(1)?;
client.recall_preset(1)?;
```

### Step 5: Update Type Names in Your Code
```rust
// Old
fn connect_camera(addr: &str) -> Result<ViscaClient, ViscaError> {
    ViscaClient::connect_udp(addr)
}

fn handle_response(resp: ViscaResponse) -> Result<(), ViscaError> {
    // ...
}

// New
fn connect_camera(addr: &str) -> Result<Client, Error> {
    Client::connect_udp(addr)
}

fn handle_response(resp: Response) -> Result<(), Error> {
    // ...
}
```

### Step 6: Use High-Level APIs
```rust
// Old - manual VISCA units
let pan_pos = 0x0800;  // What does this mean?
let tilt_pos = 0x0000;
client.send_command(PanTiltAbsolute::new(pan_pos, tilt_pos))?;

// New - intuitive units with PTZ builder
client.ptz()
    .pan_tilt_to(45.0, -15.0)  // Degrees!
    .zoom_to_magnification(5.0)  // 5x zoom
    .wait()  // Execute sequentially
    .execute()?;
```

### Step 7: Update Error Handling
```rust
// Old - generic errors
match result {
    Err(e) => eprintln!("Error: {}", e),
    Ok(_) => {}
}

// New - specific, actionable errors
match result {
    Err(e) if e.is_retryable() => {
        sleep(e.suggested_retry_delay());
        retry()?;
    }
    Err(Error::CameraMoving) => {
        client.wait_for_completion()?;
    }
    Err(Error::OutOfRange { param, min, max }) => {
        println!("{} must be between {} and {}", param, min, max);
    }
    _ => {}
}
```

## [0.3.0] - 2025-01-06

### Added
- **Production-Ready Features**: The library is now production-ready with >90% test coverage
- **Complete Documentation**: All public APIs now have comprehensive documentation with examples
- **Unit Tests**: Added extensive unit tests for core modules including:
  - Error handling (ViscaError, AppError)
  - Session management (ViscaSession)
  - Command encoding (pan/tilt commands with validation)
- **Demo Application**: Added `demo.rs` example showcasing all library features
- **Documentation Improvements**:
  - Added trait-level documentation for `ViscaProtocol` and `ViscaCommand`
  - Added comprehensive function documentation for `send_command_and_wait`
  - Added struct-level documentation for transport types
  - Added enum documentation for response types

### Changed
- **README Updates**: Updated to reflect production readiness, removed WIP warnings
- **Documentation Examples**: Fixed async example code to prevent lifetime issues

### Fixed
- **Test Compilation**: Fixed duplicate test modules and missing methods
- **Clippy Warnings**: Resolved redundant closure warnings in async modules
- **Example Code**: Fixed command usage in async_concurrent example

### Sprint 4 Completion
This release completes Sprint 4 of the production readiness roadmap:
- ✅ Comprehensive unit test coverage
- ✅ Complete Rustdoc documentation
- ✅ All code quality checks passing (fmt, clippy)
- ✅ Demo application showcasing features
- ✅ README updated for production use

## [0.2.2] - Previous Release

### Sprint 3 - Async Support
- Added full async/await support with `AsyncViscaClient`
- Implemented concurrent command execution with automatic socket management
- Added background response handling with proper state machine
- Thread-safe design allowing client to be cloned and shared

### Sprint 2 - Protocol Improvements
- Correct ACK/Completion response handling
- Proper socket management for VISCA's two-socket limitation
- Error response classification with specific error types

### Sprint 1 - Command Coverage
- Implemented all missing VISCA commands for PTZOptics G2
- Added exposure control commands (iris, shutter, gain, etc.)
- Added color adjustment commands (saturation, hue, white balance tuning)
- Added advanced PTZ commands (absolute/relative positioning)
- Added inquiry commands for all new features

## [0.1.0] - Initial Release

- Basic VISCA over IP implementation
- Core PTZ control commands
- UDP and TCP transport support
