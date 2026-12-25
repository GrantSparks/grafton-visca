//! The owner, not the observer, owns deadlines and the exact STOP.

#![cfg(any(
    feature = "blocking",
    feature = "runtime-tokio",
    feature = "runtime-smol"
))]
#![allow(clippy::expect_used)]

use std::time::Duration;

use grafton_visca::{
    command::{focus, pan_tilt, zoom},
    config::SessionConfig,
    operation::{DriveApplication, DriveCleanup, DriveReport, DriveStopReason, HaltOutcome},
    profiles::{AnyProfile, PtzOpticsG2, SonyFr7},
    types::{
        AffectedAxes, HighResolutionZoomSpeed, IndividualCameraId, PanSpeed, PanTiltDirection,
        PanTiltSpeed, TiltSpeed,
    },
};
use grafton_visca_test_support::{
    facade_matrix,
    fake_camera::{frames, FakeCamera, ZOOM_STOP, ZOOM_TELE},
};

const CAMERA: IndividualCameraId = IndividualCameraId::CAMERA_1;
const PRESS: &[u8] = &[0x81, 1, 0x7e, 4, 0x58, 1, 0xff];
const RELEASE: &[u8] = &[0x81, 1, 0x7e, 4, 0x58, 0, 0xff];

fn fr7() -> SessionConfig {
    SessionConfig::from_compile_time::<SonyFr7>().expect("FR7 config")
}

fn config() -> SessionConfig {
    SessionConfig::from_compile_time::<PtzOpticsG2>().expect("G2 config")
}

fn assert_zoom_stopped(report: &DriveReport, reason: DriveStopReason) {
    assert_eq!(report.axes, AffectedAxes::ZOOM);
    assert_eq!(report.target, CAMERA);
    assert_eq!(report.stop_reason, reason, "{report:?}");
    assert!(
        matches!(report.application, DriveApplication::Applied),
        "{report:?}"
    );
    let halt = report.halt.as_ref().expect("STOP");
    assert!(matches!(halt.zoom, HaltOutcome::Applied), "{report:?}");
    assert!(matches!(halt.pan_tilt, HaltOutcome::NotRequested));
    assert!(matches!(halt.focus, HaltOutcome::NotRequested));
}

facade_matrix! {
    fn unsupported_or_out_of_bounds_drives_never_reach_the_wire() {
        let fake = FakeCamera::acking(1);
        let session = open!(fake, config()).expect("G2");
        let camera = session.camera::<AnyProfile>(CAMERA).expect("runtime camera");
        for invalid in [Duration::ZERO, Duration::from_micros(999), Duration::from_millis(10_001)] {
            assert!(wait!(camera.drive_for(&zoom::Tele, invalid)).is_err());
        }
        assert!(wait!(camera.drive_for(&focus::PushAutoFocusPress, DriveReport::MIN_DURATION)).is_err());
        assert!(wait!(camera.drive_for(
            &zoom::WideHighResolution::new(HighResolutionZoomSpeed::MIN),
            DriveReport::MAX_DURATION,
        )).is_err());
        let fast = pan_tilt::Drive::new(PanTiltDirection::Left,
            PanTiltSpeed::new(PanSpeed::MAX, TiltSpeed::MAX));
        assert!(wait!(camera.drive_for(&fast, DriveReport::MAX_DURATION)).is_err());
        assert!(fake.writes().is_empty());
        assert!(session.take_drive_reports().is_empty());
        wait!(session.close()).expect("close");
    }

    fn closing_waits_for_the_matching_stop_and_preserves_its_outcome() {
        let fake = FakeCamera::acking(1);
        let session = open!(fake, config()).expect("G2");
        let camera = session.camera::<PtzOpticsG2>(CAMERA).expect("static camera");
        let (report, ()) = together!({
            wait!(camera.drive_for(&zoom::Tele, DriveReport::MAX_DURATION)).expect("drive")
        }, {
            wait_for_reads!(fake, 2);
            wait!(session.clone().close()).expect("close");
            assert_eq!(fake.writes(), [ZOOM_TELE, ZOOM_STOP]);
        });
        assert_zoom_stopped(&report, DriveStopReason::Shutdown);
        assert_eq!(report.cleanup, DriveCleanup::ZoomStop);
        assert!(session.take_drive_reports().is_empty());
    }

    fn high_resolution_zoom_and_held_focus_use_distinct_stop_encodings() {
        let fake = FakeCamera::visca(|_, answer| {
            answer.reply(frames::ack(1)).reply(frames::complete(1));
        });
        let config = fr7();
        let session = open!(fake, config).expect("FR7 session");
        let camera = session.camera::<SonyFr7>(CAMERA).expect("FR7 camera");
        let duration = DriveReport::MAX_DURATION;
        let (zoom, ()) = together!({
            let drive = zoom::TeleHighResolution::new(HighResolutionZoomSpeed::MAX);
            wait!(camera.drive_for(&drive, duration)).expect("high-resolution drive")
        }, {
            wait_for_reads!(fake, 2);
            session.shutdown().expect("request shutdown");
        });
        assert_zoom_stopped(&zoom, DriveStopReason::Shutdown);
        assert_eq!(zoom.cleanup, DriveCleanup::ZoomHighResolutionStop);
        wait!(session.close()).expect("close");
        let session = open!(fake, config).expect("FR7 session");
        let camera = session.camera::<AnyProfile>(CAMERA).expect("runtime camera");
        let (hold, ()) = together!({
            wait!(camera.drive_for(&focus::PushAutoFocusPress, duration)).expect("hold")
        }, {
            wait_for_reads!(fake, 6);
            session.shutdown().expect("request shutdown");
        });
        assert_eq!(hold.axes, AffectedAxes::FOCUS);
        assert_eq!(hold.cleanup, DriveCleanup::PushAutoFocusRelease);
        assert!(matches!(hold.halt.expect("release").focus, HaltOutcome::Applied));
        wait!(session.close()).expect("close");
        assert_eq!(fake.take_payloads(), [
            vec![0x81, 1, 0x7e, 4, 0x17, 2, 7, 15, 15, 14, 0xff],
            vec![0x81, 1, 0x7e, 4, 0x17, 0, 0, 0, 0, 0, 0xff],
            PRESS.to_vec(),
            RELEASE.to_vec(),
        ]);
    }
}

#[cfg(any(
    feature = "runtime-tokio",
    all(
        feature = "test-utils",
        any(feature = "blocking", feature = "runtime-smol")
    )
))]
mod deadlines {
    use super::*;
    use grafton_visca::{config::OperationalTuning, tuning::RetryLimit, types::ZoomPosition};
    use grafton_visca_test_support::fake_camera::FOCUS_STOP;

    const INTERVAL: Duration = Duration::from_millis(500);
    const WIDE: &[u8] = &[0x81, 1, 4, 7, 3, 0xff];
    const NEAR: &[u8] = &[0x81, 1, 4, 8, 3, 0xff];
    const PAN_STOP: &[u8] = &[0x81, 1, 6, 1, 12, 10, 3, 3, 0xff];
    const SET_ZOOM: &[u8] = &[0x81, 1, 4, 0x47, 1, 0, 0, 0, 0xff];

    facade_matrix! {
        paused:
        fn shutdown_preserves_every_cleanup_with_a_full_ordinary_queue() {
            for pan_last in [false, true] {
                let fake = FakeCamera::visca(|request, reply| {
                    if request[1] != 9 {
                        reply.reply(frames::ack(1)).reply(frames::complete(1));
                    }
                });
                let config = fr7().with_admission_capacity(std::num::NonZeroUsize::MIN);
                let session = open!(fake, config).expect("FR7");
                let camera = session.camera::<SonyFr7>(CAMERA).expect("camera");
                let pan = pan_tilt::Drive::new(PanTiltDirection::Left,
                    PanTiltSpeed::new(PanSpeed::new(3).expect("pan"), TiltSpeed::new(3).expect("tilt")));
                let duration = DriveReport::MAX_DURATION;
                let mut holds = Vec::new();
                let stops = if pan_last {
                    [ZOOM_STOP, FOCUS_STOP, RELEASE, PAN_STOP]
                } else {
                    [ZOOM_STOP, PAN_STOP, FOCUS_STOP, RELEASE]
                };
                for stop in stops {
                    let (hold, cleanup) = match stop {
                        ZOOM_STOP => (camera.start_drive_for(&zoom::Tele, duration), DriveCleanup::ZoomStop),
                        PAN_STOP => (camera.start_drive_for(&pan, duration), DriveCleanup::PanTiltStop),
                        FOCUS_STOP => (camera.start_drive_for(&focus::Near, duration), DriveCleanup::FocusStop),
                        RELEASE => (camera.start_drive_for(&focus::PushAutoFocusPress, duration), DriveCleanup::PushAutoFocusRelease),
                        _ => unreachable!(),
                    };
                    holds.push((hold.expect("drive admitted"), cleanup));
                    wait_for_reads!(fake, 2 * holds.len());
                    // The wire records a read before the owner processes it.
                    // Cross the owner boundary before reusing the sole slot.
                    let metrics = wait!(session.metrics()).expect("owner turn");
                    assert_eq!(metrics.terminal, holds.len() as u64);
                }
                let querying = camera.clone();
                let (inquiry, ()) = together!({
                    wait!(querying.power().status())
                }, {
                    wait_for_writes!(fake, 5);
                    wait!(session.clone().close()).expect("close");
                });
                assert!(inquiry.is_err());
                assert_eq!(&fake.take_payloads()[5..], &stops);
                for (mut hold, expected) in holds {
                    let report = wait!(hold.wait(None)).expect("wait").expect("ready").take().expect("report");
                    assert_eq!(report.cleanup, expected);
                    assert!(matches!(report.application, DriveApplication::Applied));
                    assert_eq!(report.stop_reason, DriveStopReason::Shutdown);
                    report.halt.expect("cleanup").into_result().expect("confirmed");
                }
                assert!(session.take_drive_reports().is_empty());
            }
        }

        fn one_halt_covers_the_button_and_manual_focus_in_either_order() {
            for bounded in [false, true] {
                for press_first in [false, true] {
                    let fake = FakeCamera::visca(|_, reply| {
                        reply.reply(frames::ack(1)).reply(frames::complete(1));
                    });
                    let session = open!(fake, fr7()).expect("FR7");
                    let camera = session.camera::<SonyFr7>(CAMERA).expect("camera");
                    let mut holds = Vec::new();
                    for press in [press_first, !press_first] {
                        if bounded {
                            holds.push(if press {
                                camera.start_drive_for(&focus::PushAutoFocusPress, INTERVAL * 4)
                            } else {
                                camera.start_drive_for(&focus::Near, INTERVAL * 4)
                            }.expect("drive"));
                            wait_for_reads!(fake, 2 * holds.len());
                        } else {
                            let mut op = if press {
                                wait!(camera.focus().push_auto_focus_press())
                            } else {
                                wait!(camera.focus().near())
                            }.expect("ordinary drive");
                            wait!(op.applied()).expect("applied");
                        }
                    }
                    let halt = wait!(camera.motion().stop_all()).expect("halt");
                    assert!(matches!(halt.focus, HaltOutcome::Applied));
                    halt.into_result().expect("all confirmed");
                    assert_eq!(&fake.take_payloads()[2..], &[PAN_STOP, ZOOM_STOP, FOCUS_STOP, RELEASE]);
                    for mut hold in holds {
                        let report = wait!(hold.wait(None)).expect("wait").expect("ready").take().expect("report");
                        assert_eq!(report.stop_reason, DriveStopReason::Superseded);
                        assert!(report.halt.is_none());
                    }
                    let mut next = wait!(camera.focus().near()).expect("new movement");
                    wait!(next.applied()).expect("applied");
                    pause!(INTERVAL * 5);
                    wait!(session.close()).expect("close");
                    assert_eq!(fake.take_payloads(), [NEAR]);
                }
            }
        }

        fn a_failed_focus_action_leaves_only_its_own_deadline_armed() {
            for failed in [FOCUS_STOP, RELEASE] {
                let mut reject = true;
                let fake = FakeCamera::visca(move |frame, answer| {
                    if frame == failed && std::mem::take(&mut reject) {
                        answer.reply([0x90, 0x60, 0x41, 0xff]);
                    } else {
                        answer.reply(frames::ack(1)).reply(frames::complete(1));
                    }
                });
                let session = open!(fake, fr7()).expect("FR7");
                let camera = session.camera::<SonyFr7>(CAMERA).expect("camera");
                let mut press = camera.start_drive_for(&focus::PushAutoFocusPress, INTERVAL * 4).expect("press");
                wait_for_reads!(fake, 2);
                let mut manual = camera.start_drive_for(&focus::Near, INTERVAL * 4).expect("manual");
                wait_for_reads!(fake, 4);
                let halt = wait!(camera.motion().stop_all()).expect("halt");
                assert_eq!(fake.take_payloads(), [PRESS, NEAR, PAN_STOP, ZOOM_STOP, FOCUS_STOP, RELEASE]);
                assert!(matches!(halt.focus, HaltOutcome::Failed(_)));
                for (action, result) in [(FOCUS_STOP, halt.focus_stop()), (RELEASE, halt.push_auto_focus_release())] {
                    if action == failed {
                        assert!(matches!(result, HaltOutcome::Failed(_)));
                    } else {
                        assert!(matches!(result, HaltOutcome::Applied));
                    }
                }
                assert!(halt.into_result().is_err());
                if failed == RELEASE {
                    assert!(wait!(camera.focus().push_auto_focus_press()).is_err());
                }
                for (action, pending) in [(FOCUS_STOP, &mut manual), (RELEASE, &mut press)] {
                    let report = wait!(pending.wait(None)).expect("wait").expect("ready").take().expect("report");
                    if action == failed {
                        assert_eq!(report.stop_reason, DriveStopReason::Expired);
                        assert!(matches!(report.halt.expect("retried").focus, HaltOutcome::Applied));
                    } else {
                        assert_eq!(report.stop_reason, DriveStopReason::Superseded);
                        assert!(report.halt.is_none());
                    }
                }
                pause!(INTERVAL);
                wait!(session.close()).expect("close");
                assert_eq!(fake.take_payloads(), [failed]);
            }
        }

        fn abandoned_focus_failures_are_identifiable_after_close_and_redelivery() {
            for (press_first, failed) in [(true, RELEASE), (false, FOCUS_STOP)] {
                let fake = FakeCamera::visca(move |frame, reply| {
                    if frame == failed {
                        reply.reply([0x90, 0x60, 0x41, 0xff]);
                    } else {
                        reply.reply(frames::ack(1)).reply(frames::complete(1));
                    }
                });
                let session = open!(fake, fr7()).expect("FR7");
                let camera = session.camera::<SonyFr7>(CAMERA).expect("camera");
                let mut holds = Vec::new();
                for press in [press_first, !press_first] {
                    holds.push(if press {
                        camera.start_drive_for(&focus::PushAutoFocusPress, DriveReport::MAX_DURATION)
                    } else {
                        camera.start_drive_for(&focus::Near, DriveReport::MAX_DURATION)
                    }.expect("drive"));
                    wait_for_reads!(fake, 2 * holds.len());
                }
                drop(holds);
                wait_for_writes!(fake, 4);
                wait!(session.clone().close()).expect("close");
                let mut claims = session.claim_drive_reports();
                assert_eq!(claims.len(), 2);
                assert!(session.take_drive_reports().is_empty());
                for claim in &mut claims {
                    let report = claim.report().expect("borrow");
                    assert_eq!(report.axes, AffectedAxes::FOCUS);
                    assert_eq!(report.stop_reason, DriveStopReason::Abandoned);
                    let halt = report.halt.as_ref().expect("cleanup");
                    let release = report.cleanup == DriveCleanup::PushAutoFocusRelease;
                    let (action, other) = if release {
                        (halt.push_auto_focus_release(), halt.focus_stop())
                    } else {
                        assert_eq!(report.cleanup, DriveCleanup::FocusStop);
                        (halt.focus_stop(), halt.push_auto_focus_release())
                    };
                    assert!(matches!(other, HaltOutcome::NotRequested));
                    if release == press_first {
                        assert!(matches!(action, HaltOutcome::Failed(_)));
                    } else {
                        assert!(matches!(action, HaltOutcome::Applied));
                        assert!(claim.take().is_some());
                    }
                }
                drop(claims);
                let failed_reports = session.take_drive_reports();
                assert_eq!(failed_reports.len(), 1);
                assert_eq!(failed_reports[0].cleanup, if press_first {
                    DriveCleanup::PushAutoFocusRelease
                } else {
                    DriveCleanup::FocusStop
                });
                assert!(session.claim_drive_reports().is_empty());
            }
        }

        fn observation_and_delivery_keep_the_original_result_slot() {
            let fake = FakeCamera::acking(1);
            let config = config().with_admission_capacity(std::num::NonZeroUsize::MIN);
            let session = open!(fake, config).expect("G2");
            let camera = session.camera::<AnyProfile>(CAMERA).expect("camera");
            for _ in 0..4 {
                let mut pending = camera.start_drive_for(&zoom::Tele, INTERVAL).expect("queued");
                assert!(wait!(pending.wait(Some(INTERVAL / 2))).expect("wait").is_none());
                let delivery = wait!(pending.wait(None)).expect("result").expect("ready");
                assert_zoom_stopped(delivery.report().expect("borrow"), DriveStopReason::Expired);
                assert!(wait!(pending.wait(None)).is_err());
                drop(delivery);
            }
            let mut deliveries = session.claim_drive_reports();
            assert_eq!(deliveries.len(), 4);
            assert!(session.take_drive_reports().is_empty());
            assert!(matches!(
                camera.start_drive_for(&zoom::Wide, INTERVAL),
                Err(grafton_visca::Error::RuntimeQueueFull { capacity: 4, .. })
            ));
            let mut accepted = deliveries.pop().expect("claimed");
            let id = accepted.report().expect("borrow").id;
            assert_eq!(accepted.take().expect("accept").id, id);
            assert!(accepted.take().is_none());
            assert!(accepted.report().is_none());
            assert_zoom_stopped(
                &wait!(camera.drive_for(&zoom::Wide, INTERVAL)).expect("one free slot"),
                DriveStopReason::Expired,
            );
            wait!(session.clone().close()).expect("close");
            drop(deliveries);
            let reports = session.take_drive_reports();
            assert_eq!(reports.len(), 3);
            assert!(reports.iter().all(|report| report.id != id));
            assert!(session.take_drive_reports().is_empty());
            let mut expected = [ZOOM_TELE, ZOOM_STOP].repeat(4);
            expected.extend([WIDE, ZOOM_STOP]);
            assert_eq!(fake.writes(), expected);
        }

        fn press_survives_preset_and_manual_drive_and_excludes_a_second_press() {
            let fake = FakeCamera::visca(|_, reply| {
                reply.reply(frames::ack(1)).reply(frames::complete(1));
            });
            let session = open!(fake, fr7()).expect("FR7");
            let camera = session.camera::<SonyFr7>(CAMERA).expect("FR7 camera");
            let second = camera.clone();
            let press = focus::PushAutoFocusPress;
            let (hold, manual) = together!({
                wait!(camera.drive_for(&press, INTERVAL * 2)).expect("hold")
            }, {
                wait_for_reads!(fake, 2);
                assert!(matches!(
                    wait!(second.drive_for(&press, INTERVAL)),
                    Err(grafton_visca::Error::InvalidRequest { .. })
                ));
                assert!(wait!(second.focus().push_auto_focus_press()).is_err());
                let slot = grafton_visca::types::PresetNumber::new(1).expect("slot");
                let mut preset = wait!(second.presets().recall(slot)).expect("preset");
                wait!(preset.applied()).expect("recall applied");
                wait!(second.drive_for(&focus::Near, INTERVAL * 3)).expect("manual")
            });
            for report in [hold, manual] {
                assert_eq!(report.target, CAMERA);
                assert!(matches!(report.application, DriveApplication::Applied));
                assert_eq!(report.stop_reason, DriveStopReason::Expired);
                assert!(!report.replacement_unconfirmed);
                assert!(matches!(report.halt.expect("cleanup").focus, HaltOutcome::Applied));
            }
            wait!(session.close()).expect("close");
            assert_eq!(fake.take_payloads(), [
                PRESS, &[0x81, 1, 4, 0x3f, 2, 1, 0xff], NEAR, RELEASE, FOCUS_STOP
            ]);
        }

        fn rejected_release_retains_evidence_and_blocks_repress_until_recovered() {
            let mut reject = true;
            let fake = FakeCamera::visca(move |frame, answer| {
                if frame == RELEASE && std::mem::take(&mut reject) {
                    answer.reply([0x90, 0x60, 0x41, 0xff]);
                } else {
                    answer.reply(frames::ack(1)).reply(frames::complete(1));
                }
            });
            let session = open!(fake, fr7()).expect("FR7");
            let camera = session.camera::<AnyProfile>(CAMERA).expect("FR7 camera");
            let press = focus::PushAutoFocusPress;
            let report = wait!(camera.drive_for(&press, INTERVAL)).expect("hold");
            assert!(matches!(report.application, DriveApplication::Applied));
            assert_eq!(report.stop_reason, DriveStopReason::Expired);
            assert!(matches!(report.halt.expect("release").focus, HaltOutcome::Failed(_)));
            assert!(wait!(camera.drive_for(&press, INTERVAL)).is_err());
            let mut recovery = wait!(camera.focus().push_auto_focus_release()).expect("release");
            wait!(recovery.applied()).expect("recovered");
            let report = wait!(camera.drive_for(&press, INTERVAL)).expect("next hold");
            assert!(matches!(report.halt.expect("release").focus, HaltOutcome::Applied));
            wait!(session.close()).expect("close");
            assert_eq!(fake.take_payloads(), [PRESS, RELEASE, RELEASE, PRESS, RELEASE]);
        }

        fn shutdown_pumps_the_stop_without_starting_queued_ordinary_work() {
            let fake = FakeCamera::acking(1);
            let config = config().with_tuning(OperationalTuning::new()
                .with_command_spacing(Duration::from_secs(1)));
            let session = open!(fake, config).expect("G2");
            let camera = session.camera::<PtzOpticsG2>(CAMERA).expect("camera");
            let second = camera.clone();
            let (drive, ()) = together!({
                wait!(camera.drive_for(&zoom::Tele, DriveReport::MAX_DURATION)).expect("drive")
            }, {
                wait_for_reads!(fake, 2);
                wait!(second.focus().near()).expect("focus admission").detach();
                wait!(session.clone().close()).expect("close");
            });
            assert_zoom_stopped(&drive, DriveStopReason::Shutdown);
            assert_eq!(fake.writes(), [ZOOM_TELE, ZOOM_STOP]);
        }

        fn queue_time_counts_and_an_unwritten_drive_cannot_retire_the_old_stop() {
            let fake = FakeCamera::acking(1);
            let config = config().with_tuning(OperationalTuning::new()
                .with_command_spacing(Duration::from_secs(1)));
            let session = open!(fake, config).expect("G2");
            let camera = session.camera::<PtzOpticsG2>(CAMERA).expect("G2 camera");
            let second = camera.clone();
            let (first, queued) = together!({
                wait!(camera.drive_for(&zoom::Tele, Duration::from_secs(2))).expect("first")
            }, {
                wait_for_reads!(fake, 2);
                wait!(second.drive_for(&zoom::Wide, INTERVAL)).expect("queued")
            });
            assert_zoom_stopped(&first, DriveStopReason::Expired);
            assert_eq!(queued.stop_reason, DriveStopReason::NotStarted);
            assert_eq!(queued.cleanup, DriveCleanup::ZoomStop);
            assert!(matches!(queued.application, DriveApplication::Failed(_)));
            assert!(queued.halt.is_none());
            pause!(Duration::from_secs(3));
            assert_eq!(fake.writes(), [ZOOM_TELE, ZOOM_STOP]);
            wait!(session.close()).expect("close");
        }

        fn only_confirmed_application_retires_an_older_drive() {
            for reject in [false, true] {
                let fake = FakeCamera::new(move |frame, answer| {
                    if reject && frame == WIDE {
                        answer.reply([0x90, 0x60, 0x41, 0xff]);
                    } else {
                        answer.reply(frames::ack(1)).reply(frames::complete(1));
                    }
                });
                let config = config().with_tuning(OperationalTuning::new().with_retry_limit(RetryLimit::MIN));
                let session = open!(fake, config).expect("G2");
                let camera = session.camera::<PtzOpticsG2>(CAMERA).expect("G2 camera");
                let second = camera.clone();
                let started = now!();
                let (first, replacement) = together!({
                    wait!(camera.drive_for(&zoom::Tele, INTERVAL)).expect("first")
                }, {
                    wait_for_reads!(fake, 2);
                    wait!(second.drive_for(&zoom::Wide, Duration::from_secs(2))).expect("replacement")
                });
                if reject {
                    assert_zoom_stopped(&first, DriveStopReason::Expired);
                    assert_eq!(replacement.stop_reason, DriveStopReason::NotStarted);
                    assert!(now!() - started < Duration::from_secs(1));
                } else {
                    assert_eq!(first.stop_reason, DriveStopReason::Superseded);
                    assert_eq!(first.cleanup, DriveCleanup::ZoomStop);
                    assert!(first.halt.is_none());
                    assert_zoom_stopped(&replacement, DriveStopReason::Expired);
                    assert!(now!() - started >= Duration::from_secs(2));
                }
                assert_eq!(fake.writes(), [ZOOM_TELE, WIDE, ZOOM_STOP]);
                wait!(session.close()).expect("close");
            }
        }

        fn ack_is_insufficient_even_when_the_replacement_has_a_socket() {
            let fake = FakeCamera::new(|frame, answer| match frame {
                SET_ZOOM => { answer.reply(frames::ack(1)); }
                ZOOM_STOP => { answer.reply(frames::ack(2)).reply(frames::complete(2)); }
                _ => { answer.reply(frames::ack(1)).reply(frames::complete(1)); }
            });
            let session = open!(fake, config()).expect("G2");
            let camera = session.camera::<AnyProfile>(CAMERA).expect("runtime camera");
            let second = camera.clone();
            let (first, ()) = together!({
                wait!(camera.drive_for(&zoom::Tele, INTERVAL)).expect("first")
            }, {
                wait_for_reads!(fake, 2);
                let position = ZoomPosition::new(4096).expect("zoom");
                wait!(second.zoom().set_position(position)).expect("targeted").detach();
                wait_for_reads!(fake, 3);
            });
            assert_zoom_stopped(&first, DriveStopReason::Expired);
            assert!(first.replacement_unconfirmed);
            assert_eq!(fake.writes(), [ZOOM_TELE, SET_ZOOM, ZOOM_STOP]);
            wait!(session.close()).expect("close");
        }

        fn independent_axes_keep_their_own_deadlines() {
            let fake = FakeCamera::acking(1);
            let session = open!(fake, config()).expect("G2");
            let camera = session.camera::<PtzOpticsG2>(CAMERA).expect("camera");
            let second = camera.clone();
            let (first, other) = together!({
                wait!(camera.drive_for(&zoom::Tele, INTERVAL)).expect("first")
            }, {
                wait_for_reads!(fake, 2);
                wait!(second.drive_for(&focus::Near, INTERVAL * 2)).expect("other")
            });
            assert_zoom_stopped(&first, DriveStopReason::Expired);
            assert!(!first.replacement_unconfirmed);
            assert_eq!(other.stop_reason, DriveStopReason::Expired);
            assert!(matches!(other.halt.expect("focus STOP").focus, HaltOutcome::Applied));
            assert_eq!(fake.writes(), [ZOOM_TELE, NEAR, ZOOM_STOP, FOCUS_STOP]);
            wait!(session.close()).expect("close");
        }

        fn a_delayed_ack_does_not_extend_the_drive_or_establish_application() {
            let fake = FakeCamera::new(|frame, answer| {
                if frame == ZOOM_STOP {
                    answer.reply(frames::ack(2)).reply(frames::complete(2));
                }
            });
            let session = open!(fake, config()).expect("G2");
            let camera = session.camera::<PtzOpticsG2>(CAMERA).expect("camera");
            let (report, ()) = together!({
                wait!(camera.drive_for(&zoom::Tele, INTERVAL)).expect("drive")
            }, {
                wait_for_writes!(fake, 1);
                pause!(Duration::from_millis(100));
                fake.push(frames::ack(1));
                wait_for_reads!(fake, 1);
            });
            assert_eq!(report.stop_reason, DriveStopReason::Expired);
            assert!(matches!(report.application, DriveApplication::Unconfirmed));
            assert!(matches!(report.halt.expect("STOP").zoom, HaltOutcome::Applied));
            assert_eq!(fake.writes(), [ZOOM_TELE, ZOOM_STOP]);
            wait!(session.close()).expect("close");
        }

        fn uncertain_delivery_expedites_the_stop() {
            let fake = FakeCamera::new(|frame, answer| {
                if frame == ZOOM_TELE {
                    answer.fail_send(std::io::Error::other("uncertain datagram").into());
                } else {
                    answer.reply(frames::ack(1)).reply(frames::complete(1));
                }
            });
            let config = config().with_tuning(OperationalTuning::new().with_retry_limit(RetryLimit::MIN));
            let session = open!(fake, config).expect("G2");
            let camera = session.camera::<AnyProfile>(CAMERA).expect("camera");
            let started = now!();
            let report = wait!(camera.drive_for(&zoom::Tele, DriveReport::MAX_DURATION)).expect("drive");
            assert_eq!(report.stop_reason, DriveStopReason::DriveFailed);
            assert!(matches!(report.application, DriveApplication::Failed(_)));
            assert!(report.halt.is_some());
            assert!(now!() - started < DriveReport::MAX_DURATION);
            assert_eq!(fake.writes(), [ZOOM_TELE, ZOOM_STOP]);
            wait!(session.close()).expect("close");
        }

        fn a_missing_stop_reply_does_not_erase_drive_application() {
            let fake = FakeCamera::new(|frame, answer| {
                if frame == ZOOM_TELE {
                    answer.reply(frames::ack(1)).reply(frames::complete(1));
                }
            });
            let config = config().with_tuning(OperationalTuning::new().with_retry_limit(RetryLimit::MIN));
            let session = open!(fake, config).expect("G2");
            let camera = session.camera::<AnyProfile>(CAMERA).expect("runtime camera");
            let report = wait!(camera.drive_for(&zoom::Tele, INTERVAL)).expect("drive");
            assert_eq!(report.stop_reason, DriveStopReason::Expired);
            assert!(matches!(report.application, DriveApplication::Applied));
            assert!(matches!(report.halt.expect("STOP").zoom, HaltOutcome::Failed(_)));
            assert_eq!(fake.writes(), [ZOOM_TELE, ZOOM_STOP]);
            wait!(session.close()).expect("close");
        }
    }
}

#[cfg(any(feature = "runtime-tokio", feature = "runtime-smol"))]
mod abandonment {
    use super::*;
    use grafton_visca::{r#async::Session, runtime::Executor, Error};
    use grafton_visca_test_support::runtime_matrix;
    use std::num::NonZeroUsize;

    async fn abandoned_saturated_drive_preserves_failed_stop<E: Executor>(executor: E) {
        let fake = FakeCamera::new(|frame, answer| {
            if frame == ZOOM_TELE {
                answer.reply(frames::ack(1));
            } else {
                answer.reply([0x90, 0x60, 0x41, 0xff]);
            }
        });
        let config = config().with_admission_capacity(NonZeroUsize::MIN);
        let session = Session::open(fake.async_wire(), &config, executor.clone())
            .await
            .expect("G2");
        let camera = session.camera::<PtzOpticsG2>(CAMERA).expect("camera");
        let mut drive = Box::pin(camera.drive_for(&zoom::Tele, DriveReport::MAX_DURATION));
        assert!(futures_lite::future::poll_once(&mut drive).await.is_none());
        fake.wait_for_reads_async(&executor, 1).await;
        assert!(matches!(
            camera.zoom().wide().await,
            Err(Error::RuntimeQueueFull { .. })
        ));
        drop(drive);
        fake.wait_for_writes_async(&executor, 2).await;
        session.clone().close().await.expect("close");
        let reports = session.take_drive_reports();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].stop_reason, DriveStopReason::Abandoned);
        assert!(matches!(
            reports[0].application,
            DriveApplication::Unconfirmed
        ));
        assert!(matches!(
            reports[0].halt.as_ref().expect("STOP").zoom,
            HaltOutcome::Failed(_)
        ));
        assert!(session.take_drive_reports().is_empty());
        assert_eq!(fake.writes(), [ZOOM_TELE, ZOOM_STOP]);
    }

    runtime_matrix!(abandoned_saturated_drive_preserves_failed_stop);

    async fn abandoned_press_is_released_after_focus_movement<E: Executor>(executor: E) {
        let fake = FakeCamera::visca(|_, answer| {
            answer.reply(frames::ack(1)).reply(frames::complete(1));
        });
        let session = Session::open(fake.async_wire(), &fr7(), executor.clone())
            .await
            .expect("FR7");
        let camera = session.camera::<SonyFr7>(CAMERA).expect("FR7 camera");
        let mut hold =
            Box::pin(camera.drive_for(&focus::PushAutoFocusPress, DriveReport::MAX_DURATION));
        assert!(futures_lite::future::poll_once(&mut hold).await.is_none());
        fake.wait_for_reads_async(&executor, 2).await;
        let position = grafton_visca::types::FocusPosition::new(4096).expect("position");
        let mut movement = camera.focus().set_position(position).await.expect("focus");
        movement.applied().await.expect("applied");
        drop(hold);
        fake.wait_for_writes_async(&executor, 3).await;
        session.clone().close().await.expect("close");
        let reports = session.take_drive_reports();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].stop_reason, DriveStopReason::Abandoned);
        assert!(matches!(
            reports[0].halt.as_ref().expect("release").focus,
            HaltOutcome::Applied
        ));
        assert_eq!(
            fake.take_payloads(),
            [PRESS, &[0x81, 1, 4, 0x48, 1, 0, 0, 0, 0xff], RELEASE]
        );
    }

    runtime_matrix!(abandoned_press_is_released_after_focus_movement);
}
