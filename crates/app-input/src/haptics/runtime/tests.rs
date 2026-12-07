use super::*;
#[test]
fn route_changes_drop_pending_media_voice_and_stale_reports() {
    let runtime = Runtime::offline();
    let route = Route {
        generation: 4,
        device: Some("sony".into()),
        bluetooth: true,
        microphone: true,
        ..Default::default()
    };
    assert!(runtime.route(route.clone()));
    runtime.speaker(vec![[0.5; 2]; 480]);
    let epoch = runtime.epoch.load(Ordering::Acquire);
    {
        let mut s = runtime.shared.lock().unwrap();
        s.reports.push_back((epoch, vec![0x39]));
        s.voice.push_back([0.5; 480]);
    }
    assert!(runtime.route(Route {
        generation: 5,
        microphone: false,
        ..route
    }));
    assert!(runtime.reports().is_empty());
    assert!(runtime.voice().is_empty());
    assert!(runtime.shared.lock().unwrap().input.is_empty());
    for _ in 0..40 {
        runtime.push(vec![0; 128]);
    }
    assert_eq!(runtime.shared.lock().unwrap().input.len(), 24);
    runtime.route(Route::default());
    runtime.push(vec![0; 128]);
    assert!(runtime.shared.lock().unwrap().input.is_empty());
    runtime.shutdown();
    runtime.shutdown();
    assert!(runtime.stop.load(Ordering::Acquire));
}
