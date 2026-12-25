//! Enumerate every cut between admission, dispatch, ACK and completion of a
//! replacement, with the older completion on either side. All events use
//! explicit instants and the same owner turns in every feature configuration.

use super::*;
use crate::{
    command::{focus, semantics::StopCommand, zoom},
    operation::{AppliedOnly, DriveStopReason},
    prepared::{self, test_support::prepare_operation, ClassSelection},
    profiles::PtzOpticsG2,
    runtime::engine::{DecodedFrame, DecodedResponse, Transmission},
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
    let frames = vec![DecodedFrame {
        target: TargetSlot::CAMERA_1,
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
        for overlap in [false, true] {
            if !overlap && outcome == AppliedWhileStopQueued {
                continue;
            }
            for late_first in [false, true] {
                scenario(outcome, overlap, late_first);
            }
        }
    }
}

fn scenario(outcome: Replacement, overlap: bool, late_first: bool) {
    use Replacement::*;
    let (handle, mut core) = owner_with_capacity(4);
    let at = Instant::now();
    let target = TargetRegistration::from_profile(
        TargetSlot::CAMERA_1,
        ProfileSpec::from_compile_time::<PtzOpticsG2>().unwrap(),
    );
    let tuning = OperationalTuning::new().with_retry_limit(RetryLimit::MIN);
    let halt =
        |stop| prepared::prepare_drive_halt(&target, handle.validated_tuning(), stop).unwrap();
    let first =
        prepare_operation::<AppliedOnly, _>(&zoom::Tele, &target, tuning, ClassSelection::Request)
            .unwrap();
    let (guard, original) = handle
        .begin_drive(
            first,
            halt(StopCommand::ZoomStop),
            Duration::from_millis(500),
            at,
        )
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
    let (next, stop) = if overlap {
        (
            prepare_operation::<AppliedOnly, _>(
                &zoom::Wide,
                &target,
                tuning,
                ClassSelection::Request,
            )
            .unwrap(),
            StopCommand::ZoomStop,
        )
    } else {
        (
            prepare_operation::<AppliedOnly, _>(
                &focus::Near,
                &target,
                tuning,
                ClassSelection::Request,
            )
            .unwrap(),
            StopCommand::FocusStop,
        )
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
    let (claim, replacement) = handle
        .begin_drive(next, halt(stop), duration, next_at)
        .unwrap();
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
    if overlap && matches!(outcome, Applied | AppliedWhileStopQueued) {
        if outcome == AppliedWhileStopQueued {
            let step = core.handle(stop.unwrap(), &mut Datagrams, due, false);
            pump(&mut core, step, due, &mut writes);
            assert_eq!(writes.len(), 2);
            reply(
                &mut core,
                due,
                DecodedResponse::Completion {
                    socket: Some(ViscaSocket::S2),
                },
                &mut writes,
            );
            let wake = due + Duration::from_millis(100);
            let step = core.handle(OwnerEvent::Wake, &mut Datagrams, wake, false);
            pump(&mut core, step, wake, &mut writes);
            assert_eq!(
                writes.len(),
                2,
                "an old STOP must not reach a confirmed replacement"
            );
        } else {
            assert!(stop.is_none());
        }
        let report = original.end.try_recv().unwrap().receive().unwrap();
        assert_eq!(report.stop_reason, DriveStopReason::Superseded);
        assert!(report.halt.is_none());
    } else {
        let step = core.handle(stop.unwrap(), &mut Datagrams, due, false);
        pump(&mut core, step, due, &mut writes);
        assert_eq!(
            writes.last().unwrap(),
            &[0x81, 1, 4, 7, 0, 0xff],
            "{outcome:?}"
        );
        reply(&mut core, due, DecodedResponse::Ack { socket }, &mut writes);
        reply(
            &mut core,
            due,
            DecodedResponse::Completion { socket },
            &mut writes,
        );
        core.state.collect_drive_stops(Ok(due));
        // Drop after the report was sent but before the caller next polls.
        assert!(!original.end.is_empty());
        drop(original);
        let mut abandoned = handle.drive_reports.take();
        assert_eq!(abandoned.len(), 1);
        let report = abandoned.pop().unwrap();
        assert_eq!(report.stop_reason, DriveStopReason::Expired);
        assert_eq!(
            report.replacement_unconfirmed,
            overlap && outcome == Ack,
            "{outcome:?}"
        );
        assert!(matches!(
            report.halt.unwrap().zoom,
            crate::HaltOutcome::Applied
        ));
    }
    guard.complete();
}
