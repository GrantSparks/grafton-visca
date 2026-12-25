use super::*;
use fake_camera::{FOCUS_STOP, ZOOM_STOP, ZOOM_TELE};

const MOVE: &str = "visca_set_zoom";
const DRIVE: &str = "visca_drive_zoom";
const PT_STOP: &[u8] = &[0x81, 1, 6, 1, 0x0c, 0x0a, 3, 3, 0xff];

fn set(wait: &str) -> Value {
    json!({"position":4096,"wait":wait})
}

fn drive(ms: u64) -> Value {
    json!({"direction":"in","duration_ms":ms})
}

async fn sent(fake: &FakeCamera, count: usize) {
    fake.wait_for_writes_async(&TokioExecutor::from_current().unwrap(), count)
        .await;
}

#[tokio::test(start_paused = true)]
async fn observation_timeout_keeps_the_original_move_while_ack_and_application_are_distinct() {
    let fake = FakeCamera::new(|frame, reply| {
        assert_eq!(frame, SET_ZOOM);
        reply.reply([0x90, 0x41, 0xff]);
    });
    let session = session(&fake).await;
    let server = server(&session);
    let client = connect(server.clone(), Operator::default(), false).await;
    let other = connect(server.clone(), Operator::default(), false).await;
    let mut progress = client.service().progress.subscribe();
    let mut args = set("settled");
    args["timeout_ms"] = json!(250.0);
    let pending = error(&client, MOVE, args).await;
    assert_eq!(pending["status"], "observation_timeout");
    assert_eq!(pending["error"]["stage"], "observation", "{pending}");
    assert_eq!(pending["error"]["certainty"], "still_live");
    assert_eq!(pending["error"]["recovery"], "wait_again");
    assert_eq!(pending["admitted"], true);
    assert_eq!(pending["ack_observed"], true);
    assert_eq!(pending["applied"], false);
    assert_eq!(progress.try_recv().unwrap(), 1.0);
    assert_eq!(progress.try_recv().unwrap(), 2.0);
    assert_eq!(pending["requested"], json!({"position":4096}));
    assert_eq!(pending["unit"], "position_code");
    assert!(pending["expires_in_ms"].as_u64().unwrap() > 0);
    let resume = json!({"camera":"lectern","operation":pending["operation"],"wait":"settled"});
    assert_eq!(
        pending["next_call"],
        json!({"name":"visca_wait","arguments":resume})
    );
    error(&other, "visca_wait", resume.clone()).await;
    fake.push([0x90, 0x51, 0xff]);
    let confirmed = follow(&client, &pending["next_call"]).await;
    assert_eq!(confirmed["requested"], pending["requested"]);
    assert_eq!(
        confirmed["next_call"],
        json!({"name":"visca_read","arguments":read("lectern")})
    );
    assert_eq!(confirmed["status"], "settled");
    assert_eq!(confirmed["settlement"]["evidence"], "profile_completion");
    assert_eq!(confirmed["operation"], pending["operation"]);
    assert_eq!(confirmed["applied"], true);
    tokio::time::advance(Duration::from_secs(121)).await;
    error(&client, "visca_wait", resume).await;
    assert_eq!(fake.writes(), [SET_ZOOM]);
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn incompatible_settlement_wait_offers_an_applied_wait_on_the_same_receipt() {
    let fake = FakeCamera::acking(1);
    let camera = session(&fake).await;
    let service = server(&camera);
    let client = connect(service.clone(), Operator::default(), false).await;
    let stop = call(&client, "visca_zoom", json!({"action":"stop"})).await;
    let reference = stop["operation"].as_str().unwrap();
    let invalid = error(
        &client,
        "visca_wait",
        json!({"operation":reference,"wait":"settled"}),
    )
    .await;
    assert_eq!(
        invalid["next_call"],
        json!({"name":"visca_wait","arguments":{
            "camera":"lectern","operation":reference,"wait":"applied"
        }})
    );
    let applied = follow(&client, &invalid["next_call"]).await;
    assert_eq!(applied["status"], "applied");
    assert_eq!(applied["operation"], reference);
    assert_eq!(applied["rest"], "unverified");
    assert_eq!(fake.writes(), [ZOOM_STOP]);
    service.shutdown().await.unwrap();
    camera.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn resumed_wait_can_observe_a_late_ack_without_replaying_the_move() {
    let fake = FakeCamera::silent();
    let session = session(&fake).await;
    let server = server(&session);
    let client = connect(server.clone(), Operator::default(), true).await;
    let pending = call(&client, MOVE, set("admitted")).await;
    sent(&fake, 1).await;
    assert_eq!(pending["ack_observed"], false);
    let args = json!({"operation":pending["operation"],"timeout_ms":50});
    let (observed, ()) = tokio::join!(error(&client, "visca_wait", args.clone()), async {
        tokio::time::sleep(Duration::from_millis(10)).await;
        fake.push([0x90, 0x41, 0xff]);
    });
    assert_eq!(observed["status"], "observation_timeout");
    assert_eq!(observed["ack_observed"], true);
    assert_eq!(observed["applied"], false);
    fake.push([0x90, 0x51, 0xff]);
    assert_eq!(observed["next_call"], pending["next_call"]);
    let result = follow(&client, &observed["next_call"]).await;
    assert_eq!(result["ack_observed"], true);
    assert_eq!(result["applied"], true);
    assert_eq!(fake.writes(), [SET_ZOOM]);
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

async fn polling_camera(fake: &FakeCamera) -> (Session, ViscaServer) {
    use grafton_visca_test_support::profile_fixtures::CombinedZoomTypedSupport;
    let config = SessionConfig::from_compile_time::<CombinedZoomTypedSupport>().unwrap();
    let session = Session::open(
        fake.async_wire(),
        &config,
        TokioExecutor::from_current().unwrap(),
    )
    .await
    .unwrap();
    let service = ViscaServer::builder()
        .camera("lectern", session.camera::<AnyProfile>(CAMERA).unwrap())
        .access(Access::Control)
        .build()
        .unwrap();
    (session, service)
}

#[tokio::test(start_paused = true)]
async fn newer_motion_supersedes_unfinished_polled_settlement_and_an_older_drive_timer() {
    let fake = FakeCamera::acking(1);
    let (session, server) = polling_camera(&fake).await;
    let client = connect(server.clone(), Operator::default(), true).await;
    let first = call(&client, MOVE, set("applied")).await;
    let mut old = Box::pin(error(&client, DRIVE, drive(1000)));
    tokio::select! {
        _=sent(&fake,2)=>{},
        _=&mut old=>panic!("timed drive ended before expiry"),
    }
    let mut host_move = session
        .camera::<AnyProfile>(CAMERA)
        .unwrap()
        .zoom()
        .set_position(grafton_visca::types::ZoomPosition::new(4096).unwrap())
        .await
        .unwrap();
    host_move.applied().await.unwrap();
    let superseded = old.await;
    assert_eq!(superseded["status"], "superseded");
    let wait = json!({"operation":first["operation"],"wait":"settled"});
    let reply = error(&client, "visca_wait", wait).await;
    assert_eq!(reply["status"], "superseded");
    assert_eq!(reply["axes"], json!(["zoom"]));
    assert_eq!(reply["applied"], true);
    assert_eq!(
        fake.writes(),
        [SET_ZOOM, ZOOM_TELE, SET_ZOOM],
        "an older timer cannot halt a newer host move"
    );
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn expiry_abandonment_and_shutdown_stop_the_drive_without_touching_other_axes() {
    for reason in ["expired", "abandoned", "shutdown"] {
        let fake = FakeCamera::acking(1);
        let session = session(&fake).await;
        let server = server(&session);
        let client = connect(server.clone(), Operator::default(), true).await;
        let mut action = Box::pin(client.call_tool(request(DRIVE, drive(3000))));
        tokio::select! {
            _=sent(&fake,1)=>{},
            _=&mut action=>panic!("drive ended early"),
        }
        let start = tokio::time::Instant::now();
        match reason {
            "expired" => {
                let data = action.await.unwrap().structured_content.unwrap();
                assert_eq!(data["stop_reason"], "expired");
                assert_eq!(data["rest"], "unverified");
                assert_eq!(data["halt_report"]["zoom"]["status"], "applied");
                assert_eq!(data["halt_report"]["pan_tilt"]["status"], "not_requested");
                assert_eq!(data["halt_report"]["focus"]["status"], "not_requested");
                assert!(start.elapsed() >= Duration::from_millis(2900));
            }
            "abandoned" => drop(action),
            _ => {
                server.shutdown().await.unwrap();
                drop(action);
            }
        }
        sent(&fake, 2).await;
        if reason != "expired" {
            assert!(
                start.elapsed() < Duration::from_secs(1),
                "prompt STOP on {reason}"
            );
        }
        tokio::time::advance(Duration::from_secs(5)).await;
        server.shutdown().await.unwrap();
        assert_eq!(fake.writes(), [ZOOM_TELE, ZOOM_STOP], "{reason}");
        session.close().await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn lost_drive_reply_still_gets_stop_and_a_partial_stop_is_never_reported_as_rest() {
    let fake = FakeCamera::new(|frame, reply| match frame {
        ZOOM_TELE => {
            reply.reply([0x90, 0x41, 0xff]);
        }
        ZOOM_STOP => {
            reply.reply([0x90, 0x42, 0xff]).reply([0x90, 0x52, 0xff]);
        }
        _ => panic!("unexpected frame {frame:?}"),
    });
    let camera = session(&fake).await;
    let service = server(&camera);
    let client = connect(service.clone(), Operator::default(), false).await;
    let reply = error(&client, DRIVE, drive(500)).await;
    assert_eq!(reply["status"], "unconfirmed");
    assert_eq!(reply["applied"], false);
    assert_eq!(reply["halt_report"]["zoom"]["status"], "applied");
    assert_eq!(reply["rest"], "unverified");
    assert_eq!(fake.writes(), [ZOOM_TELE, ZOOM_STOP]);
    service.shutdown().await.unwrap();
    camera.close().await.unwrap();

    let fake = FakeCamera::new(|frame, reply| {
        if frame == ZOOM_STOP {
            reply.reply([0x90, 0x60, 0x41, 0xff]);
        } else {
            reply.reply([0x90, 0x41, 0xff]).reply([0x90, 0x51, 0xff]);
        }
    });
    let camera = session(&fake).await;
    let service = server(&camera);
    let client = connect(service.clone(), Operator::default(), false).await;
    let caps = call(
        &client,
        "visca_capabilities",
        json!({"group":"motion","action":"stop_all"}),
    )
    .await;
    let stop = &caps["actions"]["stop_all"];
    assert_eq!(stop["axes"], caps["motion"]["stop_axes"]);
    assert_eq!(stop["completion"], "halt_report");
    let reply = error(&client, "visca_stop_all", json!({})).await;
    assert_eq!(reply["status"], "partial_failure");
    assert_eq!(reply["halt_report"]["pan_tilt"]["status"], "applied");
    assert_eq!(reply["halt_report"]["focus"]["status"], "applied");
    assert_eq!(reply["halt_report"]["zoom"]["status"], "error");
    assert_eq!(reply["rest"], "unverified");
    assert_eq!(reply["verification"], stop["verification"]);
    assert_eq!(reply["verification"]["source"], "position_samples");
    assert_eq!(reply["next_call"], stop["verification"]["call"]);
    assert_eq!(reply["next_call"]["arguments"]["axes"], stop["axes"]);
    assert_eq!(fake.writes(), [PT_STOP, ZOOM_STOP, FOCUS_STOP]);
    service.shutdown().await.unwrap();
    camera.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn stop_has_reserved_capacity_while_an_operation_waits() {
    let fake = FakeCamera::new(|frame, reply| {
        if frame == SET_ZOOM {
            reply.reply([0x90, 0x41, 0xff]);
        } else {
            reply.reply([0x90, 0x42, 0xff]).reply([0x90, 0x52, 0xff]);
        }
    });
    let cfg = SessionConfig::from_compile_time::<PtzOpticsG2>()
        .unwrap()
        .with_admission_capacity(1.try_into().unwrap());
    let session = Session::open(
        fake.async_wire(),
        &cfg,
        TokioExecutor::from_current().unwrap(),
    )
    .await
    .unwrap();
    let server = server(&session);
    let client = connect(server.clone(), Operator::default(), false).await;
    let mut ongoing = Box::pin(client.call_tool(request(MOVE, set("applied"))));
    tokio::select! {
        _=sent(&fake,1)=>{},
        _=&mut ongoing=>panic!("no application reply yet"),
    }
    error(&client, "visca_power", json!({"action":"on"})).await;
    let halt = call(&client, "visca_stop_all", json!({})).await;
    assert_eq!(halt["status"], "completed");
    assert_eq!(fake.writes(), [SET_ZOOM, PT_STOP, ZOOM_STOP, FOCUS_STOP]);
    drop(ongoing);
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn cancelling_an_operation_requests_command_cancel_without_claiming_rest() {
    let fake = FakeCamera::new(|frame, reply| match frame {
        SET_ZOOM => {
            reply.reply([0x90, 0x41, 0xff]);
        }
        [0x81, 0x21, 0xff] => {
            reply.reply([0x90, 0x61, 0x04, 0xff]);
        }
        _ => panic!("unexpected write {frame:?}"),
    });
    let (session, server) = polling_camera(&fake).await;
    let client = connect(server.clone(), Operator::default(), true).await;
    let pending = call(&client, MOVE, set("admitted")).await;
    sent(&fake, 1).await;
    let params = json!({"operation":pending["operation"]});
    let first = error(&client, "visca_wait", params.clone());
    let second = error(&client, "visca_wait", params.clone());
    tokio::pin!(first, second);
    tokio::select! {
        _=&mut first=>panic!("move has no completion"),
        _=&mut second=>panic!("move has no completion"),
        _=tokio::time::sleep(Duration::from_millis(5))=>{},
    }
    let cancelled = timeout(
        Duration::from_millis(500),
        call(&client, "visca_cancel", params),
    )
    .await
    .expect("cancel must bypass every queued observer");
    assert_eq!(cancelled["outcome"], "cancelled");
    assert_eq!(cancelled["rest"], "unverified");
    for interrupted in [first.await, second.await] {
        assert_eq!(interrupted["status"], "observation_interrupted");
        assert_eq!(interrupted["operation"], pending["operation"]);
        assert_eq!(interrupted["error"]["recovery"], "wait_again");
    }
    assert_eq!(fake.writes(), [SET_ZOOM, &[0x81, 0x21, 0xff][..]]);
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn polled_settlement_and_motion_are_stability_evidence_only() {
    let fake = FakeCamera::new(|frame, reply| match frame {
        SET_ZOOM => {
            reply.reply([0x90, 0x41, 0xff]).reply([0x90, 0x51, 0xff]);
        }
        READ_ZOOM => {
            reply.reply([0x90, 0x50, 0x02, 0, 0, 0, 0xff]);
        }
        _ => panic!("unexpected write {frame:?}"),
    });
    let (session, server) = polling_camera(&fake).await;
    let client = connect(server.clone(), Operator::default(), true).await;
    let settled = call(&client, MOVE, set("settled")).await;
    assert_eq!(settled["settlement"]["evidence"], "observed_stable");
    assert_eq!(settled["settlement"]["axes"], json!(["zoom"]));
    for action in ["is_moving", "wait_until_idle"] {
        let observed = call(
            &client,
            "visca_motion",
            json!({"action":action,"axes":["zoom"]}),
        )
        .await;
        assert_eq!(observed["moving"], false);
        assert_eq!(observed["evidence"], "position_samples");
    }
    let actual = call(
        &client,
        "visca_read",
        json!({"group":"zoom","property":"position"}),
    )
    .await;
    assert_eq!(actual["value"], 8192, "the camera can be stable elsewhere");
    assert_eq!(
        fake.writes()
            .iter()
            .filter(|w| w.as_slice() == SET_ZOOM)
            .count(),
        1
    );
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

async fn fr7_server() -> (FakeCamera, Session, ViscaServer, Client) {
    fr7_with_rejection(None).await
}

async fn fr7_with_rejection(
    mut reject: Option<&'static [u8]>,
) -> (FakeCamera, Session, ViscaServer, Client) {
    let fake = FakeCamera::visca(move |frame, answer| {
        if reject == Some(frame) {
            reject = None;
            answer.reply([0x90, 0x60, 0x41, 0xff]);
        } else {
            answer.reply([0x90, 0x41, 0xff]).reply([0x90, 0x51, 0xff]);
        }
    });
    let config = SessionConfig::new(ProfileId::SonyFr7.spec().unwrap());
    let session = Session::open(
        fake.async_wire(),
        &config,
        TokioExecutor::from_current().unwrap(),
    )
    .await
    .unwrap();
    let server = ViscaServer::builder()
        .camera("fr7", session.camera::<AnyProfile>(CAMERA).unwrap())
        .access(Access::Control)
        .build()
        .unwrap();
    let client = connect(server.clone(), Operator::default(), true).await;
    (fake, session, server, client)
}

#[tokio::test(start_paused = true)]
async fn halt_covers_both_host_focus_actions_and_preserves_independent_errors() {
    const PRESS: &[u8] = &[0x81, 1, 0x7e, 4, 0x58, 1, 0xff];
    const RELEASE: &[u8] = &[0x81, 1, 0x7e, 4, 0x58, 0, 0xff];
    const NEAR: &[u8] = &[0x81, 1, 4, 8, 3, 0xff];
    for failed in [None, Some(FOCUS_STOP), Some(RELEASE)] {
        let (fake, session, server, client) = fr7_with_rejection(failed).await;
        let host = session.camera::<AnyProfile>(CAMERA).unwrap();
        host.focus()
            .push_auto_focus_press()
            .await
            .unwrap()
            .applied()
            .await
            .unwrap();
        host.focus().near().await.unwrap().applied().await.unwrap();
        let halt = if failed.is_some() {
            error(&client, "visca_stop_all", json!({})).await
        } else {
            call(&client, "visca_stop_all", json!({})).await
        };
        assert_eq!(
            fake.take_payloads(),
            [PRESS, NEAR, PT_STOP, ZOOM_STOP, FOCUS_STOP, RELEASE]
        );
        assert_eq!(halt["rest"], "unverified");
        assert_eq!(
            halt["status"],
            if failed.is_some() {
                "partial_failure"
            } else {
                "completed"
            }
        );
        let report = &halt["halt_report"];
        assert_eq!(
            report["focus"]["status"],
            if failed.is_some() { "error" } else { "applied" }
        );
        for (key, wire) in [
            ("focus_stop", FOCUS_STOP),
            ("push_auto_focus_release", RELEASE),
        ] {
            assert_eq!(
                report[key]["status"],
                if failed == Some(wire) {
                    "error"
                } else {
                    "applied"
                }
            );
        }
        if failed == Some(RELEASE) {
            assert!(host.focus().push_auto_focus_press().await.is_err());
            let recovered = call(&client, "visca_stop_all", json!({})).await;
            assert_eq!(
                recovered["halt_report"]["push_auto_focus_release"]["status"],
                "applied"
            );
            assert_eq!(
                recovered["halt_report"]["focus_stop"]["status"],
                "not_requested"
            );
            assert_eq!(fake.take_payloads(), [PT_STOP, ZOOM_STOP, RELEASE]);
        }
        server.shutdown().await.unwrap();
        session.close().await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn sony_drives_use_the_matching_high_resolution_stop_and_button_release() {
    let (fake, session, server, client) = fr7_server().await;
    for (tool, axis, action) in [
        (
            "visca_drive_zoom_high_resolution",
            "zoom",
            json!({"direction":"in","speed":32766,"duration_ms":500}),
        ),
        ("visca_hold_auto_focus", "focus", json!({"duration_ms":500})),
    ] {
        let reply = call(&client, tool, action).await;
        assert_eq!(reply["stop_reason"], "expired");
        assert_eq!(
            reply["cleanup"],
            if axis == "zoom" {
                "zoom_high_resolution_stop"
            } else {
                "push_auto_focus_release"
            }
        );
        assert_eq!(reply["halt_report"][axis]["status"], "applied");
    }
    assert_eq!(
        fake.take_payloads(),
        [
            vec![0x81, 1, 0x7e, 4, 0x17, 2, 7, 15, 15, 14, 0xff],
            vec![0x81, 1, 0x7e, 4, 0x17, 0, 0, 0, 0, 0, 0xff],
            vec![0x81, 1, 0x7e, 4, 0x58, 1, 0xff],
            vec![0x81, 1, 0x7e, 4, 0x58, 0, 0xff],
        ]
    );
    // Explicit STOP during a hold must also release it. Zoom retains its
    // own last drive family across an unrelated focus operation.
    let mut held = Box::pin(error(
        &client,
        "visca_hold_auto_focus",
        json!({"duration_ms":5000}),
    ));
    tokio::select! {
        _ = sent(&fake,1) => {},
        _ = &mut held => panic!("drive ended early"),
    }
    let report = call(&client, "visca_stop_all", json!({})).await;
    assert_eq!(report["halt_report"]["focus"]["status"], "applied");
    assert_eq!(held.await["status"], "superseded");
    let frames = fake.take_payloads();
    assert_eq!(
        frames.len(),
        4,
        "the original timer must not release a second time"
    );
    assert_eq!(frames[2], [0x81, 1, 0x7e, 4, 0x17, 0, 0, 0, 0, 0, 0xff]);
    assert_eq!(frames[3], [0x81, 1, 0x7e, 4, 0x58, 0, 0xff]);

    let reply = call(
        &client,
        "visca_drive_focus",
        json!({"direction":"far","duration_ms":500}),
    )
    .await;
    assert_eq!(reply["halt_report"]["focus"]["status"], "applied");
    assert_eq!(
        fake.take_payloads(),
        [vec![0x81, 1, 4, 8, 2, 0xff], FOCUS_STOP.to_vec()]
    );
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn rejected_replacement_preserves_the_timed_zoom_stop() {
    let fake = FakeCamera::new(|frame, reply| {
        if frame == SET_ZOOM {
            reply.reply([0x90, 0x60, 0x41, 0xff]);
        } else {
            reply.reply([0x90, 0x41, 0xff]).reply([0x90, 0x51, 0xff]);
        }
    });
    let session = session(&fake).await;
    let server = server(&session);
    let client = connect(server.clone(), Operator::default(), true).await;
    let mut drive_call = Box::pin(result(&client, DRIVE, drive(1000)));
    tokio::select! {
        _ = sent(&fake, 1) => {},
        _ = &mut drive_call => panic!("drive returned before expiry"),
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    let rejected = error(&client, MOVE, set("applied")).await;
    assert_eq!(rejected["error"]["kind"], "not_executable");
    let outcome = drive_call.await.structured_content.unwrap();
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
    let frames = fake.writes();
    assert_eq!(frames[0], ZOOM_TELE);
    assert_eq!(frames.last().unwrap(), ZOOM_STOP, "{outcome}");
}

#[tokio::test(start_paused = true)]
async fn rejected_or_cancelled_host_move_keeps_the_original_stop_deadline() {
    for cancel in [false, true] {
        let fake = FakeCamera::new(|frame, reply| match frame {
            SET_ZOOM => {
                reply.reply([0x90, 0x60, 0x41, 0xff]);
            }
            ZOOM_TELE | ZOOM_STOP => {
                reply.reply([0x90, 0x41, 0xff]).reply([0x90, 0x51, 0xff]);
            }
            _ => panic!("unexpected frame {frame:?}"),
        });
        let mut config = SessionConfig::from_compile_time::<PtzOpticsG2>().unwrap();
        if cancel {
            config = config.with_tuning(
                grafton_visca::config::OperationalTuning::new()
                    .with_command_spacing(Duration::from_millis(500)),
            );
        }
        let session = Session::open(
            fake.async_wire(),
            &config,
            TokioExecutor::from_current().unwrap(),
        )
        .await
        .unwrap();
        let server = server(&session);
        let client = connect(server.clone(), Operator::default(), true).await;
        let mut first = Box::pin(call(&client, DRIVE, drive(1500)));
        tokio::select! {
            _ = sent(&fake, 1) => {},
            _ = &mut first => panic!("drive ended before the host move"),
        }
        let start = tokio::time::Instant::now();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut next = session
            .camera::<AnyProfile>(CAMERA)
            .unwrap()
            .zoom()
            .set_position(grafton_visca::types::ZoomPosition::new(4096).unwrap())
            .await
            .unwrap();
        if cancel {
            assert_eq!(
                next.cancel().await.unwrap(),
                grafton_visca::operation::CancellationOutcome::Cancelled
            );
            assert_eq!(fake.writes(), [ZOOM_TELE]);
        } else {
            assert!(next.applied().await.is_err());
            assert_eq!(fake.writes()[1], SET_ZOOM);
        }
        let result = first.await;
        assert_eq!(result["stop_reason"], "expired");
        assert_eq!(result["halt_report"]["zoom"]["status"], "applied");
        assert!(start.elapsed() >= Duration::from_millis(1450));
        assert_eq!(fake.writes().last().unwrap(), ZOOM_STOP);
        server.shutdown().await.unwrap();
        session.close().await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn ack_alone_does_not_take_over_a_drive_at_expiry() {
    let fake = FakeCamera::new(|frame, reply| match frame {
        ZOOM_TELE => {
            reply.reply([0x90, 0x41, 0xff]).reply([0x90, 0x51, 0xff]);
        }
        SET_ZOOM => {
            reply.reply([0x90, 0x41, 0xff]);
        }
        ZOOM_STOP => {
            reply.reply([0x90, 0x42, 0xff]).reply([0x90, 0x52, 0xff]);
        }
        _ => panic!("unexpected frame {frame:?}"),
    });
    let camera = session(&fake).await;
    let service = server(&camera);
    let client = connect(service.clone(), Operator::default(), false).await;
    let mut drive_call = Box::pin(call(&client, DRIVE, drive(500)));
    tokio::select! {
        _ = sent(&fake, 1) => {},
        _ = &mut drive_call => panic!("drive ended before the second move"),
    }
    call(&client, MOVE, set("admitted")).await;
    let drive = drive_call.await;
    assert_eq!(drive["replacement_unconfirmed"], true, "{drive}");
    assert_eq!(drive["halt_report"]["zoom"]["status"], "applied");
    assert_eq!(drive["rest"], "unverified");
    assert_eq!(fake.writes(), [ZOOM_TELE, SET_ZOOM, ZOOM_STOP]);
    service.shutdown().await.unwrap();
    camera.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_second_timed_drive_takes_over_only_after_application() {
    const WIDE: &[u8] = &[0x81, 1, 4, 7, 3, 0xff];
    for reject in [false, true] {
        let fake = FakeCamera::new(move |frame, reply| {
            if frame == WIDE && reject {
                reply.reply([0x90, 0x60, 0x41, 0xff]);
            } else {
                reply.reply([0x90, 0x41, 0xff]).reply([0x90, 0x51, 0xff]);
            }
        });
        let camera = session(&fake).await;
        let service = server(&camera);
        let client = connect(service.clone(), Operator::default(), false).await;
        let other = connect(service.clone(), Operator::default(), true).await;
        let mut first = Box::pin(result(&client, DRIVE, drive(1000)));
        tokio::select! {
            _ = sent(&fake, 1) => {},
            _ = &mut first => panic!("drive ended before the second drive"),
        }
        let start = tokio::time::Instant::now();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let second = result(&other, DRIVE, json!({"direction":"out","duration_ms":2000}))
            .await
            .structured_content
            .unwrap();
        let first = first.await.structured_content.unwrap();
        if reject {
            assert_eq!(second["stop_reason"], "not_started", "{second}");
            assert_eq!(first["stop_reason"], "expired");
            assert!(start.elapsed() >= Duration::from_millis(950));
            assert!(start.elapsed() < Duration::from_millis(1500));
        } else {
            assert_eq!(first["stop_reason"], "superseded");
            assert_eq!(second["stop_reason"], "expired");
            assert!(start.elapsed() >= Duration::from_millis(2050));
        }
        let frames = fake.writes();
        assert_eq!(frames[0], ZOOM_TELE);
        assert_eq!(frames[1], WIDE);
        assert!(frames[1..frames.len() - 1].iter().all(|f| f == WIDE));
        assert_eq!(frames.last().unwrap(), ZOOM_STOP);
        service.shutdown().await.unwrap();
        camera.close().await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn queued_drive_cannot_start_after_expiry_or_interrupt_an_earlier_drive() {
    let fake = FakeCamera::acking(1);
    let config = SessionConfig::from_compile_time::<PtzOpticsG2>()
        .unwrap()
        .with_tuning(
            grafton_visca::config::OperationalTuning::new()
                .with_command_spacing(Duration::from_secs(1)),
        );
    let camera = Session::open(
        fake.async_wire(),
        &config,
        TokioExecutor::from_current().unwrap(),
    )
    .await
    .unwrap();
    let service = server(&camera);
    let client = connect(service.clone(), Operator::default(), true).await;
    let mut first = Box::pin(call(&client, DRIVE, drive(2000)));
    tokio::select! {
        _ = sent(&fake, 1) => {},
        _ = &mut first => panic!("drive ended early"),
    }
    let second = error(&client, DRIVE, drive(150)).await;
    assert_eq!(second["stop_reason"], "not_started");
    assert_eq!(first.await["stop_reason"], "expired");
    tokio::time::advance(Duration::from_secs(3)).await;
    assert_eq!(fake.writes(), [ZOOM_TELE, ZOOM_STOP]);
    service.shutdown().await.unwrap();
    camera.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn shutdown_reports_a_failed_drive_stop_even_when_the_client_disappears() {
    let fake = FakeCamera::new(|frame, reply| match frame {
        ZOOM_TELE => {
            reply.reply([0x90, 0x41, 0xff]).reply([0x90, 0x51, 0xff]);
        }
        ZOOM_STOP => {
            reply.reply([0x90, 0x60, 0x41, 0xff]);
        }
        _ => panic!("unexpected frame {frame:?}"),
    });
    let camera = session(&fake).await;
    let service = server(&camera);
    let client = connect(service.clone(), Operator::default(), true).await;
    let mut drive_call = Box::pin(client.call_tool(request(DRIVE, drive(3000))));
    tokio::select! {
        _ = sent(&fake, 1) => {},
        _ = &mut drive_call => panic!("drive ended early"),
    }
    drop(drive_call);
    assert!(service.shutdown().await.is_err());
    assert!(
        service.shutdown().await.is_err(),
        "shutdown cannot lose an unresolved failure"
    );
    assert_eq!(fake.writes()[1], ZOOM_STOP);
    camera.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_different_stop_on_the_same_axis_does_not_retire_the_matching_stop() {
    let (fake, session, server, client) = fr7_server().await;
    let push = &[0x81, 1, 0x7e, 4, 0x58, 1, 0xff][..];
    let release = &[0x81, 1, 0x7e, 4, 0x58, 0, 0xff][..];
    let far = &[0x81, 1, 4, 8, 2, 0xff][..];
    let fine = &[0x81, 1, 0x7e, 4, 0x17, 2, 0, 0, 0, 2, 0xff][..];
    let fine_stop = &[0x81, 1, 0x7e, 4, 0x17, 0, 0, 0, 0, 0, 0xff][..];
    for (tool, args, axis, stop, frames) in [
        (
            "visca_hold_auto_focus",
            json!({"duration_ms":800}),
            "focus",
            "stop",
            [push, FOCUS_STOP, release],
        ),
        (
            "visca_drive_focus",
            json!({"direction":"far","duration_ms":800}),
            "focus",
            "push_auto_focus_release",
            [far, release, FOCUS_STOP],
        ),
        (
            "visca_drive_zoom_high_resolution",
            json!({"direction":"in","speed":2,"duration_ms":800}),
            "zoom",
            "stop",
            [fine, ZOOM_STOP, fine_stop],
        ),
        (
            DRIVE,
            drive(800),
            "zoom",
            "stop_high_resolution",
            [ZOOM_TELE, fine_stop, ZOOM_STOP],
        ),
    ] {
        let mut drive = Box::pin(result(&client, tool, args));
        tokio::select! {
            _=sent(&fake,1)=>(),
            _=&mut drive=>panic!("drive ended early"),
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let stopped = call(&client, &format!("visca_{axis}"), json!({"action":stop})).await;
        assert_eq!(stopped["applied"], true);
        let observed = drive.await.structured_content.unwrap();
        assert_eq!(fake.take_payloads(), frames);
        assert_eq!(observed["stop_reason"], "expired");
        assert_eq!(observed["halt_report"][axis]["status"], "applied");
    }
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn review_mcp_press_then_host_direct_needs_release() {
    use grafton_visca::types::FocusPosition;
    let (fake, session, server, client) = fr7_server().await;
    let host = session.camera::<AnyProfile>(CAMERA).unwrap();
    let mut hold = Box::pin(result(
        &client,
        "visca_hold_auto_focus",
        json!({"duration_ms":800}),
    ));
    tokio::select! {
        _=sent(&fake,1) => (),
        _=&mut hold => panic!("hold finished before conflicting move"),
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut movement = host
        .focus()
        .set_position(FocusPosition::new(4096).unwrap())
        .await
        .unwrap();
    movement.applied().await.unwrap();
    let observed = hold.await.structured_content.unwrap();
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
    assert_eq!(
        fake.take_payloads(),
        [
            vec![0x81, 1, 0x7e, 4, 0x58, 1, 0xff],
            vec![0x81, 1, 4, 0x48, 1, 0, 0, 0, 0xff],
            vec![0x81, 1, 0x7e, 4, 0x58, 0, 0xff],
        ]
    );
    assert_eq!(observed["applied"], true);
    assert_eq!(observed["stop_reason"], "expired");
    assert_eq!(observed["halt_report"]["focus"]["status"], "applied");
}
