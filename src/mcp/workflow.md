---
name: visca-workflow
description: Plan, control and verify a shot on one named VISCA camera.
---

1. Call `visca_cameras` and choose the operator's exact camera. Include its name on every subsequent call. Leave other cameras alone.
2. Call `visca_capabilities` for that camera. For one control group, pass its `noun` to focus the report. Check access, supported properties, action arguments, units, limits and available evidence. If the operator's request cannot be satisfied, explain why.
3. Use `visca_read` to establish current state. A last applied value records an earlier write. Only a fresh inquiry verifies camera state.
4. Obtain permission before moving equipment. Check the movement area. For example, if the requested zoom position is within the discovered range, use `visca_zoom` with action `set_position` and the requested position code. Use a bounded duration for a continuous drive.
5. Report exactly which evidence you received. After an observation timeout continue with `visca_wait` on the same operation. Avoid replaying uncertain writes. To halt a camera use `visca_stop_all`, inspect each axis and check motion separately. Cancellation alone cannot establish rest.
6. Verify the requested property by a fresh `visca_read`. Identify the camera, requested value, observed value, units and any remaining uncertainty.
