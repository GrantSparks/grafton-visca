use super::*;
use std::sync::atomic::{AtomicU8, Ordering};

async fn turn() {
    for _ in 0..12 {
        tokio::task::yield_now().await;
    }
}

async fn updated(subscription: &mut rmcp::service::Subscription) -> String {
    let change = timeout(BUDGET, subscription.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let ServerNotification::ResourceUpdatedNotification(change) = change else {
        panic!("expected changed URI")
    };
    change.params.uri
}

#[tokio::test(start_paused = true)]
#[allow(deprecated)]
async fn both_lifecycles_share_a_single_paced_poll_and_release_the_last_feed() {
    let code = Arc::new(AtomicU8::new(1));
    let current = code.clone();
    let fake = FakeCamera::new(move |frame, answer| {
        assert_eq!(frame, READ_ZOOM);
        answer.reply([0x90, 0x50, 0, 0, 0, current.load(Ordering::Relaxed), 0xff]);
    });
    let session = session(&fake).await;
    let server = server(&session);
    let legacy = connect(server.clone(), Operator::default(), false).await;
    let modern = connect(server.clone(), Operator::default(), true).await;
    let mut updates = legacy.service().updates.subscribe();
    legacy
        .subscribe(SubscribeRequestParams::new(LECTERN))
        .await
        .unwrap();
    assert_eq!(
        timeout(BUDGET, updates.recv()).await.unwrap().unwrap(),
        LECTERN
    );
    let filter = SubscriptionFilter::builder()
        .resource_subscription(LECTERN)
        .build();
    let mut subscription = modern.listen(filter).await.unwrap();
    assert_eq!(updated(&mut subscription).await, LECTERN);
    let sample = resource(&modern, LECTERN).await;
    assert_eq!(sample["properties"]["position"]["value"], 1);
    assert!(sample["sampled_at_ms"].is_number());
    assert_eq!(
        fake.write_count(),
        1,
        "the second subscriber joins the existing poll"
    );
    tokio::time::advance(Duration::from_millis(500)).await;
    turn().await;
    assert_eq!(fake.write_count(), 2);
    assert!(updates.try_recv().is_err(), "an identical sample is quiet");
    code.store(2, Ordering::Relaxed);
    assert_eq!(updated(&mut subscription).await, LECTERN);
    assert_eq!(updates.recv().await.unwrap(), LECTERN);
    assert_eq!(fake.write_count(), 3);
    legacy
        .unsubscribe(UnsubscribeRequestParams::new(LECTERN))
        .await
        .unwrap();
    code.store(3, Ordering::Relaxed);
    assert_eq!(updated(&mut subscription).await, LECTERN);
    assert!(updates.try_recv().is_err());
    subscription.cancel().await.unwrap();
    turn().await;
    let count = fake.write_count();
    tokio::time::advance(Duration::from_secs(4)).await;
    turn().await;
    assert_eq!(fake.write_count(), count, "no listener, no polling");
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn diagnostic_events_invalidate_the_selected_resource() {
    let fake = FakeCamera::acking(1);
    let session = session(&fake).await;
    let server = server(&session);
    let client = connect(server.clone(), Operator::default(), true).await;
    let uri = "visca://cameras/lectern/diagnostics";
    let mut events = client
        .listen(
            SubscriptionFilter::builder()
                .resource_subscription(uri)
                .build(),
        )
        .await
        .unwrap();
    turn().await;
    assert_eq!(fake.write_count(), 0);
    let args = json!({"action":"set_multicast","multicast":true});
    call(&client, "visca_streaming", args).await;
    assert_eq!(updated(&mut events).await, uri);
    let last = resource(&client, uri).await;
    assert_eq!(last["camera"], "lectern");
    assert_eq!(last["status"], "observed");
    assert!(last["event"].is_object());
    assert_eq!(fake.write_count(), 1);
    events.cancel().await.unwrap();
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn hidden_resources_cannot_be_subscribed_by_uri() {
    let fake = FakeCamera::silent();
    let session = session(&fake).await;
    let server = ViscaServer::builder()
        .camera("lectern", session.camera::<AnyProfile>(CAMERA).unwrap())
        .authorize(|_, _| Access::Hidden)
        .build()
        .unwrap();
    let modern = connect(server.clone(), Operator::default(), true).await;
    let legacy = connect(server.clone(), Operator::default(), false).await;
    #[allow(deprecated)]
    let result = legacy.subscribe(SubscribeRequestParams::new(LECTERN)).await;
    assert!(result.is_err());
    let filter = SubscriptionFilter::builder()
        .resource_subscription(LECTERN)
        .build();
    if let Ok(mut sub) = modern.listen(filter).await {
        assert!(timeout(BUDGET, sub.next()).await.unwrap().is_err());
    }
    assert!(fake.writes().is_empty());
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}
