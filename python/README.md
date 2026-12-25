# grafton-visca for Python

Inspect camera profiles offline and use a native VISCA session over TCP, UDP
or serial on standard CPython 3.11 through 3.15.

## Installation and discovery

Use the matching binary wheel for standard CPython. A wheel contains the
native extension and type information. Running it requires neither Rust nor
an MCP service. For a local wheel, run
`python -m pip install --only-binary=:all: /path/to/the.whl`.
This development package has its own version. `RUST_BUILD` records the Rust
crate version, Git revision and compiler that produced the wheel.

```python
from grafton_visca import Camera, Profile

profile = Profile.get("ptzoptics_g2")
with Camera.tcp("192.0.2.10", profile=profile) as camera:
    print(camera.power.status().name)
    print(camera.pan_tilt.position())
    print(camera.zoom.position())
    print(camera.focus.position())
```

[Run the example](examples/inquiries.py) with a host or `host:port`.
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
