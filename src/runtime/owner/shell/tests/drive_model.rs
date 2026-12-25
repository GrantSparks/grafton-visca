//! Enumerate every cut between admission, dispatch, ACK and completion of a
//! replacement, with the older completion on either side. All events use
//! explicit instants and the same owner turns in every feature configuration.

use super::*;
use crate::{
    command::{focus, semantics::StopCommand, zoom},
    operation::{AppliedOnly, DriveStopReason},
    prepared::{self, test_support::prepare_operation, ClassSelection},
    profiles::{PtzOpticsG2, SonyFr7},
    runtime::engine::{DecodedFrame, DecodedResponse, Transmission, TransportKind, WireProtocol},
    tuning::RetryLimit,
    OperationalTuning, ProfileSpec, TargetRegistration, ViscaSocket,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Replacement {
    Withdrawn,
    ExpiredInQueue,
    ExpiredAtGate,
    AbandonedAtGate,
    AbandonedBeforeWrite,
    ExpiredBeforeWrite,
    Rejected,
    Ack,
    Applied,
    AppliedWhileStopQueued,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pair {
    ZoomReplacement,
    SeparateAxes,
    PressThenFocus,
    FocusThenPress,
}

fn pump(core: &mut OwnerShellCore, mut step: TurnStep, at: Instant, writes: &mut Vec<Vec<u8>>) {
    while let TurnStep::Drive { mut effects, then } = step {
        while let Some(staged) = core.next_transmit(&mut effects, at) {
            let Transmission::Request { wire, .. } = &staged.kind else {
                panic!("unexpected cancellation");
            };
            writes.push(wire.as_bytes().to_vec());
            core.finish_transmit(
                &staged,
                WriteOutcome::Sent(TransmissionMeta::Known),
                at,
                &mut effects,
            );
        }
        step = core.resume(then, &mut Datagrams);
    }
}

fn reply(
    core: &mut OwnerShellCore,
    at: Instant,
    response: DecodedResponse,
    writes: &mut Vec<Vec<u8>>,
) {
    reply_to(core, TargetSlot::CAMERA_1, at, response, writes)
}

fn reply_to(
    core: &mut OwnerShellCore,
    target: TargetSlot,
    at: Instant,
    response: DecodedResponse,
    writes: &mut Vec<Vec<u8>>,
) {
    let frames = vec![DecodedFrame {
        target,
        sequence: None,
        response,
    }];
    let step = core.handle(
        receive(OwnerReceive::Frames(frames.into()), at),
        &mut Datagrams,
        at,
        false,
    );
    pump(core, step, at, writes);
}

fn confirm(core: &mut OwnerShellCore, target: TargetSlot, at: Instant, writes: &mut Vec<Vec<u8>>) {
    let socket = Some(ViscaSocket::S1);
    for response in [
        DecodedResponse::Ack { socket },
        DecodedResponse::Completion { socket },
    ] {
        reply_to(core, target, at, response, writes);
    }
}

#[test]
fn replacement_interleavings_preserve_wire_order() {
    use Replacement::*;
    for outcome in [
        Withdrawn,
        ExpiredInQueue,
        ExpiredAtGate,
        AbandonedAtGate,
        AbandonedBeforeWrite,
        ExpiredBeforeWrite,
        Rejected,
        Ack,
        Applied,
        AppliedWhileStopQueued,
    ] {
        for pair in [
            Pair::ZoomReplacement,
            Pair::SeparateAxes,
            Pair::PressThenFocus,
            Pair::FocusThenPress,
        ] {
            if pair == Pair::SeparateAxes && outcome == AppliedWhileStopQueued {
                continue;
            }
            for late_first in [false, true] {
                scenario(outcome, pair, late_first);
            }
        }
    }
}

fn prepare_drive(
    handle: &OwnerHandleCore,
    target: &TargetRegistration,
    command: &(impl crate::OperationCommand<AppliedOnly> + ?Sized),
    stop: StopCommand,
) -> (
    prepared::PreparedOperation<AppliedOnly>,
    prepared::PreparedDriveStop,
) {
    let tuning = OperationalTuning::new().with_retry_limit(RetryLimit::MIN);
    let drive = prepare_operation(command, target, tuning, ClassSelection::Request).unwrap();
    let halt = prepared::prepare_drive_halt(target, handle.validated_tuning(), stop).unwrap();
    (drive, halt)
}

fn scenario(outcome: Replacement, pair: Pair, late_first: bool) {
    use Replacement::*;
    // Keep the queued-STOP cut independent of each profile's pacing floor.
    let mut policy = test_owner_policy(4, EnvelopeKind::Raw, TransportKind::Datagram);
    policy.protocol.command_spacing = Duration::from_millis(75);
    let (handle, mut core) = owner_with_policy(policy);
    let at = Instant::now();
    let profile = match pair {
        Pair::ZoomReplacement | Pair::SeparateAxes => {
            ProfileSpec::from_compile_time::<PtzOpticsG2>()
        }
        Pair::PressThenFocus | Pair::FocusThenPress => ProfileSpec::from_compile_time::<SonyFr7>(),
    };
    let target = TargetRegistration::from_profile(TargetSlot::CAMERA_1, profile.unwrap());
    let ((first, first_stop), expected): (_, &[u8]) = match pair {
        Pair::ZoomReplacement | Pair::SeparateAxes => (
            prepare_drive(&handle, &target, &zoom::Tele, StopCommand::ZoomStop),
            &[0x81, 1, 4, 7, 0, 0xff],
        ),
        Pair::PressThenFocus => (
            prepare_drive(
                &handle,
                &target,
                &focus::PushAutoFocusPress,
                StopCommand::PushAfRelease,
            ),
            &[0x81, 1, 0x7e, 4, 0x58, 0, 0xff],
        ),
        Pair::FocusThenPress => (
            prepare_drive(&handle, &target, &focus::Near, StopCommand::FocusStop),
            &[0x81, 1, 4, 8, 0, 0xff],
        ),
    };
    let (guard, original) = handle
        .begin_drive(first, first_stop, Duration::from_millis(500), at)
        .unwrap();
    let mut writes = Vec::new();
    let admission = core.receivers.admissions.try_recv().unwrap();
    let step = core.handle(
        OwnerEvent::Admission(Ok(admission)),
        &mut Datagrams,
        at,
        false,
    );
    pump(&mut core, step, at, &mut writes);
    let socket = Some(ViscaSocket::S1);
    reply(&mut core, at, DecodedResponse::Ack { socket }, &mut writes);
    if !late_first {
        reply(
            &mut core,
            at,
            DecodedResponse::Completion { socket },
            &mut writes,
        );
    }
    let (next, stop) = match pair {
        Pair::ZoomReplacement => {
            prepare_drive(&handle, &target, &zoom::Wide, StopCommand::ZoomStop)
        }
        Pair::PressThenFocus | Pair::SeparateAxes => {
            prepare_drive(&handle, &target, &focus::Near, StopCommand::FocusStop)
        }
        Pair::FocusThenPress => prepare_drive(
            &handle,
            &target,
            &focus::PushAutoFocusPress,
            StopCommand::PushAfRelease,
        ),
    };
    let expires_early = matches!(outcome, ExpiredInQueue | ExpiredAtGate | ExpiredBeforeWrite);
    let duration = Duration::from_millis(if expires_early { 5 } else { 1_000 });
    // Place the final scenario inside the pacing floor of the upcoming
    // STOP, so the replacement can complete between STOP admission and write.
    let next_at = at
        + Duration::from_millis(if outcome == AppliedWhileStopQueued {
            450
        } else {
            120
        });
    let (claim, replacement) = handle.begin_drive(next, stop, duration, next_at).unwrap();
    let mut claim = Some(claim);
    if outcome == Withdrawn {
        drop(claim.take());
    }
    let mut admission = core.receivers.admissions.try_recv().unwrap();
    let after = next_at + Duration::from_millis(10);
    if matches!(outcome, ExpiredAtGate | AbandonedAtGate) {
        // A raw release probe can retain an already claimed boundary.
        admission.claim_for_admission(next_at).unwrap();
        if outcome == AbandonedAtGate {
            drop(claim.take());
        }
    }
    let accepted = if matches!(outcome, ExpiredInQueue | ExpiredAtGate | AbandonedAtGate) {
        after
    } else {
        next_at
    };
    let step = core.handle(
        OwnerEvent::Admission(Ok(admission)),
        &mut Datagrams,
        accepted,
        false,
    );
    if matches!(outcome, ExpiredAtGate | AbandonedAtGate) {
        assert!(replacement.queued.1.try_recv().unwrap().is_err());
    }
    if outcome == AbandonedBeforeWrite {
        drop(claim.take());
    }
    pump(&mut core, step, after, &mut writes);
    match outcome {
        Rejected => reply(
            &mut core,
            after,
            DecodedResponse::Error {
                socket: None,
                code: 0x41.into(),
            },
            &mut writes,
        ),
        Ack | Applied | AppliedWhileStopQueued => {
            let socket = Some(ViscaSocket::S2);
            reply(
                &mut core,
                after,
                DecodedResponse::Ack { socket },
                &mut writes,
            );
            if outcome == Applied {
                reply(
                    &mut core,
                    after,
                    DecodedResponse::Completion { socket },
                    &mut writes,
                );
            }
        }
        _ => {}
    }
    if late_first {
        reply(
            &mut core,
            after,
            DecodedResponse::Completion { socket },
            &mut writes,
        );
    }
    assert_eq!(
        writes.len(),
        if matches!(outcome, Rejected | Ack | Applied | AppliedWhileStopQueued) {
            2
        } else {
            1
        },
        "{outcome:?}"
    );
    let due = at + Duration::from_millis(500);
    let stop = core.due_drive(due, &mut Datagrams);
    let replaces = pair == Pair::ZoomReplacement;
    let mut collected_at = due;
    if let Some(stop) = stop {
        let step = core.handle(stop, &mut Datagrams, due, false);
        pump(&mut core, step, due, &mut writes);
        if outcome == AppliedWhileStopQueued {
            assert_eq!(writes.len(), 2, "{pair:?} {writes:02x?}");
            reply(
                &mut core,
                due,
                DecodedResponse::Completion {
                    socket: Some(ViscaSocket::S2),
                },
                &mut writes,
            );
            collected_at = due + Duration::from_millis(100);
            let step = core.handle(OwnerEvent::Wake, &mut Datagrams, collected_at, false);
            pump(&mut core, step, collected_at, &mut writes);
        }
    } else {
        assert!(replaces && outcome == Applied, "{pair:?} {outcome:?}");
    }
    if replaces && matches!(outcome, Applied | AppliedWhileStopQueued) {
        assert_eq!(
            writes.len(),
            2,
            "a stale STOP must not reach a confirmed replacement"
        );
        let report = original.end.try_recv().unwrap().receive().unwrap();
        assert_eq!(report.stop_reason, DriveStopReason::Superseded);
        assert!(report.halt.is_none());
    } else {
        assert_eq!(writes.last().unwrap(), expected, "{pair:?} {outcome:?}");
        reply(
            &mut core,
            collected_at,
            DecodedResponse::Ack { socket },
            &mut writes,
        );
        reply(
            &mut core,
            collected_at,
            DecodedResponse::Completion { socket },
            &mut writes,
        );
        core.state.collect_drive_stops(Ok(collected_at));
        // Drop after the report was sent but before the caller next polls.
        assert!(!original.end.is_empty());
        drop(original);
        let mut abandoned = handle.drive_reports.take();
        assert_eq!(abandoned.len(), 1);
        let report = abandoned.pop().unwrap();
        assert_eq!(report.stop_reason, DriveStopReason::Expired);
        assert_eq!(
            report.replacement_unconfirmed,
            replaces && outcome == Ack,
            "{outcome:?}"
        );
        let halt = report.halt.unwrap();
        let selected = match pair {
            Pair::ZoomReplacement | Pair::SeparateAxes => halt.zoom,
            Pair::PressThenFocus | Pair::FocusThenPress => halt.focus,
        };
        assert!(matches!(selected, crate::HaltOutcome::Applied));
    }
    guard.complete();
}

#[test]
fn press_reservations_and_release_evidence_belong_to_one_target() {
    // Model independent addressed slots below transport selection. An actual
    // FR7 IP session has one target.
    let mut policy = test_owner_policy(4, EnvelopeKind::Raw, TransportKind::Datagram);
    policy.protocol.wire =
        WireProtocol::new(EnvelopeKind::Raw, crate::transport::AddressingMode::Serial);
    policy.targets[TargetSlot::CAMERA_2] = policy.targets[TargetSlot::CAMERA_1];
    let (handle, mut core) = owner_with_policy(policy);
    let start = Instant::now();
    let mut writes = Vec::new();
    let mut holds = Vec::new();
    for (slot, target) in [TargetSlot::CAMERA_1, TargetSlot::CAMERA_2]
        .into_iter()
        .enumerate()
    {
        let registration = TargetRegistration::from_profile(
            target,
            ProfileSpec::from_compile_time::<SonyFr7>().unwrap(),
        );
        let (press, halt) = prepare_drive(
            &handle,
            &registration,
            &focus::PushAutoFocusPress,
            StopCommand::PushAfRelease,
        );
        let at = start + Duration::from_millis(120 * slot as u64);
        let hold = handle
            .begin_drive(press, halt, Duration::from_millis(500), at)
            .unwrap();
        let admission = core.receivers.admissions.try_recv().unwrap();
        let step = core.handle(
            OwnerEvent::Admission(Ok(admission)),
            &mut Datagrams,
            at,
            false,
        );
        pump(&mut core, step, at, &mut writes);
        confirm(&mut core, target, at, &mut writes);
        holds.push((target, at, hold));
    }
    for (target, at, (claim, hold)) in holds {
        let due = at + Duration::from_millis(500);
        let stop = core.due_drive(due, &mut Datagrams).unwrap();
        let step = core.handle(stop, &mut Datagrams, due, false);
        pump(&mut core, step, due, &mut writes);
        confirm(&mut core, target, due, &mut writes);
        core.state.collect_drive_stops(Ok(due));
        let report = hold.end.try_recv().unwrap().receive().unwrap();
        claim.complete();
        assert_eq!(report.target, target.individual_camera());
        assert_eq!(report.stop_reason, DriveStopReason::Expired);
        assert!(matches!(
            report.halt.unwrap().focus,
            crate::HaltOutcome::Applied
        ));
    }
    assert_eq!(
        writes,
        [
            [0x81, 1, 0x7e, 4, 0x58, 1, 0xff],
            [0x82, 1, 0x7e, 4, 0x58, 1, 0xff],
            [0x81, 1, 0x7e, 4, 0x58, 0, 0xff],
            [0x82, 1, 0x7e, 4, 0x58, 0, 0xff],
        ]
    );
}

/// All four cleanups enter the engine before any of them can complete.
/// Fill both caller budgets after the drives apply, as if urgent commands
/// and an inquiry had just arrived at the ingress boundary.
#[test]
fn simultaneous_cleanups_keep_their_permits_after_all_observers_leave() {
    use crate::{
        command::pan_tilt,
        operation::{DriveApplication, DriveCleanup},
        types::{PanSpeed, PanTiltDirection, PanTiltSpeed, TiltSpeed},
    };
    const ZOOM: &[u8] = &[0x81, 1, 4, 7, 0, 0xff];
    const PAN: &[u8] = &[0x81, 1, 6, 1, 12, 10, 3, 3, 0xff];
    const MANUAL: &[u8] = &[0x81, 1, 4, 8, 0, 0xff];
    const BUTTON: &[u8] = &[0x81, 1, 0x7e, 4, 0x58, 0, 0xff];

    for reason in [
        DriveStopReason::Expired,
        DriveStopReason::Abandoned,
        DriveStopReason::Shutdown,
    ] {
        let target = TargetRegistration::from_profile(
            TargetSlot::CAMERA_1,
            ProfileSpec::from_compile_time::<SonyFr7>().unwrap(),
        );
        let mut policy = test_owner_policy(1, EnvelopeKind::Raw, TransportKind::Datagram);
        let reserve = target.profile().typed_stop_paths();
        assert_eq!(reserve, 4);
        policy.targets[TargetSlot::CAMERA_1]
            .as_mut()
            .unwrap()
            .control_reserve = reserve;
        let (handle, mut core) = owner_with_policy(policy);
        let pan = pan_tilt::Drive::new(
            PanTiltDirection::Left,
            PanTiltSpeed::new(PanSpeed::new(3).unwrap(), TiltSpeed::new(3).unwrap()),
        );
        let drives = [
            prepare_drive(&handle, &target, &zoom::Tele, StopCommand::ZoomStop),
            prepare_drive(&handle, &target, &pan, StopCommand::PanTiltStop),
            prepare_drive(&handle, &target, &focus::Near, StopCommand::FocusStop),
            prepare_drive(
                &handle,
                &target,
                &focus::PushAutoFocusPress,
                StopCommand::PushAfRelease,
            ),
        ];
        let start = Instant::now();
        let expires = start + Duration::from_secs(3);
        let mut writes = Vec::new();
        let mut observers = Vec::new();
        for (index, (drive, stop)) in drives.into_iter().enumerate() {
            let at = start + Duration::from_millis(index as u64 * 150);
            observers.push(handle.begin_drive(drive, stop, expires - at, at).unwrap());
            let admission = core.receivers.admissions.try_recv().unwrap();
            let step = core.handle(
                OwnerEvent::Admission(Ok(admission)),
                &mut Datagrams,
                at,
                false,
            );
            pump(&mut core, step, at, &mut writes);
            assert_eq!(writes.len(), index + 1);
            confirm(&mut core, TargetSlot::CAMERA_1, at, &mut writes);
        }
        let stop =
            prepared::prepare_drive_halt(&target, handle.validated_tuning(), StopCommand::ZoomStop)
                .unwrap();
        let _held: Vec<_> = (0..=reserve)
            .map(|_| handle.permits.try_acquire(&stop.request).unwrap())
            .collect();
        assert!(matches!(
            handle.permits.try_acquire(&stop.request),
            Err(Error::ControlReserveExhausted { reserve: 4, .. })
        ));

        let due = if reason == DriveStopReason::Expired {
            expires
        } else {
            start + Duration::from_secs(1)
        };
        if reason == DriveStopReason::Shutdown {
            assert!(core.state.begin_drive_shutdown());
        }
        for (claim, admission) in observers {
            if reason != DriveStopReason::Abandoned {
                claim.complete();
            }
            drop(admission);
        }
        for _ in 0..4 {
            let stop = core.due_drive(due, &mut Datagrams).unwrap();
            let step = core.handle(stop, &mut Datagrams, due, false);
            pump(&mut core, step, due, &mut writes);
        }
        assert_eq!(core.state.stopping.len(), 4);
        for index in 0..4 {
            let at = due + Duration::from_millis(index * 150);
            let step = core.handle(OwnerEvent::Wake, &mut Datagrams, at, false);
            pump(&mut core, step, at, &mut writes);
            confirm(&mut core, TargetSlot::CAMERA_1, at, &mut writes);
        }
        core.state
            .collect_drive_stops(Ok(due + Duration::from_secs(1)));
        assert_eq!(&writes[4..], &[ZOOM, PAN, MANUAL, BUTTON]);
        let deliveries = handle.drive_reports.claim();
        assert_eq!(deliveries.len(), 4);
        assert!(handle.drive_reports.take().is_empty());
        drop(deliveries);
        let reports = handle.drive_reports.take();
        assert_eq!(reports.len(), 4);
        for (report, cleanup) in reports.into_iter().zip([
            DriveCleanup::ZoomStop,
            DriveCleanup::PanTiltStop,
            DriveCleanup::FocusStop,
            DriveCleanup::PushAutoFocusRelease,
        ]) {
            assert_eq!(report.cleanup, cleanup);
            assert_eq!(report.stop_reason, reason);
            assert!(matches!(report.application, DriveApplication::Applied));
            report.halt.unwrap().into_result().unwrap();
        }
        assert!(handle.drive_reports.take().is_empty());
    }
}
