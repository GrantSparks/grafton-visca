---
name: visca-workflow
description: Plan, control and verify a shot on one named VISCA camera.
---

1. Call `visca_cameras` and choose the requested camera by name. Include that name on every call, even STOP. Leave other cameras alone.
2. Call `visca_capabilities` for the camera. Pick a `group` from the index, then ask for one `action` or `property`. Check access, limits, units, confirmation and verification. For a direct zoom move, inspect group `zoom` and action `set_position`.
3. Establish current state with `visca_read`. Compare the requested value to the **write** limits. Never use an out-of-range reading as a target. If the request is unsupported, explain why and leave the camera unchanged.
4. Move only with the operator's permission and a clear movement area. Follow the advertised call example with the requested values. Use `visca_set_zoom` for a zoom position code. Continuous drives require a bounded duration and a matching STOP.
5. Check the result. Admission, ACK, application and settlement are distinct. After an observation timeout, follow `next_call` to observe the same operation with `visca_wait`. Never replay an uncertain write. For urgent stopping, use `visca_stop_all`, inspect each axis and check motion separately. Cancellation alone cannot establish rest.
6. Follow the indicated verification call. Report camera, requested value, observed value, units and remaining uncertainty. A fresh inquiry checks camera state. A cached value records an earlier write. If verification is unavailable, say so.
