use super::*;

#[test]
fn client_engine_deltas_merge_on_one_adapter_and_account_for_parallel_engines() {
    let start = Instant::now();
    let frame = |nanos| {
        [1, 2].into_iter().map(|client| {
            let info = format!(
                "drm-pdev: 0000:03:00.0\ndrm-client-id: {client}\ndrm-driver: xe\ndrm-engine-render: {nanos} ns\ndrm-engine-capacity-render: 2\ndrm-engine-copy: 0 ns\n"
            );
            client_info(&info).unwrap()
        }).collect()
    };
    let mut drm = Drm::default();
    let initial = drm.update(start, frame(0), BTreeMap::new());
    assert_eq!(initial.len(), 1);
    assert!(initial[0].percent.is_none());
    let second = |s| start + Duration::from_secs(s);
    let busy = drm.update(second(1), frame(500_000_000), BTreeMap::new());
    assert_eq!(busy[0].percent, Some(50.));
    let idle = drm.update(second(2), frame(100_000_000), BTreeMap::new());
    assert_eq!(idle[0].percent, Some(0.));
    let recovered = drm.update(second(3), frame(600_000_000), BTreeMap::new());
    assert_eq!(recovered[0].percent, Some(10.));
}
