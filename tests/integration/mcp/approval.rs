use super::*;

const QUESTION: &str =
    "Store the current shot in preset 3 on lectern? This can overwrite the saved shot.";
const STORE: &[u8] = &[0x81, 1, 4, 0x3f, 1, 3, 0xff];

pub(super) fn store() -> CallToolRequestParams {
    request("visca_store_preset", json!({"camera":"lectern","preset":3}))
}

pub(super) async fn challenge(client: &Client) -> CallToolRequestParams {
    let CallToolResponse::InputRequired(prompt) = client.call_tool_once(store()).await.unwrap()
    else {
        panic!("expected confirmation")
    };
    let form = json!(prompt.input_requests);
    assert_eq!(form["confirm"]["params"]["message"], QUESTION, "{form}");
    let mut answers = InputResponses::new();
    answers.insert(
        "confirm".into(),
        json!({"action":"accept","content":{"approve":true}}),
    );
    store()
        .with_request_state(prompt.request_state.unwrap())
        .with_input_responses(answers)
}

pub(super) async fn reject(client: &Client, req: CallToolRequestParams) {
    let CallToolResponse::Complete(result) = client.call_tool_once(req).await.unwrap() else {
        panic!("expected completed refusal")
    };
    assert_eq!(result.is_error, Some(true), "{result:?}");
}

#[tokio::test(start_paused = true)]
async fn approval_is_single_use_and_bound_to_the_exact_request_and_principal() {
    let a = FakeCamera::acking(1);
    let b = FakeCamera::acking(1);
    let one = session(&a).await;
    let two = session(&b).await;
    let server = ViscaServer::builder()
        .camera("lectern", one.camera::<AnyProfile>(CAMERA).unwrap())
        .camera("wide", two.camera::<AnyProfile>(CAMERA).unwrap())
        .access(Access::Control)
        .confirmation(Confirmation::Persistent)
        // Stand in for a host that identified the request in middleware.
        .principal(|ctx| ctx.client_info().unwrap().name)
        .build()
        .unwrap();
    let client = connect(server.clone(), Operator::default(), true).await;
    let second = connect(
        server.clone(),
        Operator {
            name: "other",
            ..Default::default()
        },
        true,
    )
    .await;
    for (field, value) in [
        ("camera", json!("wide")),
        ("preset", json!(4)),
        ("preset", json!(3.0)),
    ] {
        let valid = challenge(&client).await;
        let mut changed = valid.clone();
        changed
            .arguments
            .as_mut()
            .unwrap()
            .insert(field.into(), value);
        reject(&client, changed).await;
        reject(&client, valid).await;
    }
    let valid = challenge(&client).await;
    let mut changed = valid.clone();
    changed.name = "visca_clear_preset".into();
    reject(&client, changed).await;
    reject(&client, valid).await;
    reject(&second, challenge(&client).await).await;
    let mut declined = challenge(&client).await;
    declined.input_responses.as_mut().unwrap().insert(
        "confirm".into(),
        json!({"action":"accept","content":{"approve":false}}),
    );
    reject(&client, declined).await;
    let stale = challenge(&client).await;
    tokio::time::advance(Duration::from_secs(31)).await;
    reject(&client, stale).await;
    assert!(a.writes().is_empty() && b.writes().is_empty());
    let approved = challenge(&client).await;
    let result = client.call_tool(approved.clone()).await.unwrap();
    assert_eq!(result.structured_content.unwrap()["status"], "applied");
    reject(&client, approved).await;
    assert_eq!(a.writes(), [STORE]);
    assert!(b.writes().is_empty());
    server.shutdown().await.unwrap();
    one.close().await.unwrap();
    two.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn no_approval_no_write_in_both_protocol_modes() {
    let fake = FakeCamera::acking(1);
    let session = session(&fake).await;
    let server = ViscaServer::builder()
        .camera("lectern", session.camera::<PtzOpticsG2>(CAMERA).unwrap())
        .access(Access::Control)
        .confirmation(Confirmation::Persistent)
        .build()
        .unwrap();
    for modern in [false, true] {
        for approve in [None, Some(false)] {
            let client = connect(
                server.clone(),
                Operator {
                    approve,
                    ..Default::default()
                },
                modern,
            )
            .await;
            let result = client.call_tool(store()).await.unwrap();
            assert_eq!(result.is_error, Some(true));
            assert!(fake.writes().is_empty());
        }
    }
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn confirmation_cancellation_before_admission_and_stop_while_a_form_is_open() {
    let fake = FakeCamera::acking(1);
    let session = session(&fake).await;
    let server = ViscaServer::builder()
        .camera("lectern", session.camera::<AnyProfile>(CAMERA).unwrap())
        .access(Access::Control)
        .confirmation(Confirmation::All)
        .build()
        .unwrap();
    let delay = Arc::new(tokio::sync::Notify::new());
    let client = connect(
        server.clone(),
        Operator {
            delay: Some(delay.clone()),
            ..Default::default()
        },
        false,
    )
    .await;
    let mut forms = client.service().forms.subscribe();
    let mut waiting = Box::pin(client.call_tool(store()));
    tokio::select! {
        _=&mut waiting=>panic!("write proceeded without a form"),
        msg=forms.recv()=>assert_eq!(msg.unwrap(), QUESTION),
    }
    assert_eq!(fake.write_count(), 0);
    let stop = call(&client, "visca_stop_all", json!({})).await;
    assert_eq!(stop["status"], "completed");
    assert_eq!(fake.write_count(), 3);
    drop(waiting);
    for _ in 0..12 {
        tokio::task::yield_now().await;
    }
    delay.notify_waiters();
    tokio::time::advance(Duration::from_secs(31)).await;
    assert_eq!(fake.write_count(), 3);
    assert!(!fake.writes().iter().any(|w| w == STORE));
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}
