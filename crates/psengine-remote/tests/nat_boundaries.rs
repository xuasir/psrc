use psengine_remote::holepunch::{
    allocation, predicted_ports, stun::MappingSample, PortAllocation,
};

fn samples(ordinals: &[usize], ports: &[u16]) -> Vec<MappingSample> {
    ordinals
        .iter()
        .zip(ports)
        .enumerate()
        .map(|(index, (&ordinal, &port))| MappingSample {
            server: format!("198.51.100.{}:3478", index + 1).parse().unwrap(),
            mapped: format!("203.0.113.8:{port}").parse().unwrap(),
            ordinal,
        })
        .collect()
}

#[test]
fn repeated_server_or_nonmonotonic_ordinals_preserve_unknown_confidence() {
    for ordinals in [[0, 0, 1], [2, 1, 0]] {
        assert_eq!(
            allocation(&samples(&ordinals, &[4000; 3])),
            PortAllocation::Unknown
        );
    }
    for ports in [[4000; 3], [4000, 4002, 4004]] {
        let mut repeated = samples(&[0, 1, 2], &ports);
        repeated[2].server = repeated[0].server;
        assert_eq!(allocation(&repeated), PortAllocation::Unknown);
    }
}

#[test]
fn invalid_or_cross_family_endpoints_preserve_unknown_confidence() {
    for endpoint in [
        "0.0.0.0:3478",
        "239.1.1.1:3478",
        "198.51.100.1:0",
        "[2001:db8::1]:3478",
    ] {
        let mut invalid = samples(&[0, 1, 2], &[4000; 3]);
        invalid[1].server = endpoint.parse().unwrap();
        assert_eq!(allocation(&invalid), PortAllocation::Unknown, "{endpoint}");
    }
    let mut invalid = samples(&[0, 1, 2], &[4000; 3]);
    invalid[1].mapped = "203.0.113.8:0".parse().unwrap();
    assert_eq!(allocation(&invalid), PortAllocation::Unknown);
}

#[test]
fn large_ordinal_gaps_keep_full_width_and_missing_samples_keep_step() {
    if let Ok(gap) = usize::try_from((1u64 << 32) + 1) {
        assert_eq!(
            allocation(&samples(&[0, gap, gap * 2], &[4000, 4001, 4002])),
            PortAllocation::Unknown
        );
    }
    for (ordinals, ports, expected) in [
        (
            [0, 2, 5],
            [4000, 4006, 4015],
            PortAllocation::Incremental(3),
        ),
        (
            [usize::MAX - 5, usize::MAX - 3, usize::MAX],
            [4015, 4009, 4000],
            PortAllocation::Incremental(-3),
        ),
        ([0, 2, 5], [4000, 4005, 4015], PortAllocation::Unknown),
        ([0, 1, 2], [4000, 4002, 4005], PortAllocation::Random),
        ([0, 1, 2], [1000, 33768, 4000], PortAllocation::Unknown),
    ] {
        assert_eq!(allocation(&samples(&ordinals, &ports)), expected);
    }
}

#[test]
fn predictions_keep_budget_and_valid_ports_for_extreme_steps() {
    for step in [i32::MIN, -65535, -3, 1, 3, 65535, i32::MAX] {
        for port in [1, 1024, 4000, 65535] {
            let address = format!("203.0.113.8:{port}").parse().unwrap();
            let predicted = predicted_ports(address, PortAllocation::Incremental(step), usize::MAX);
            assert!(predicted.len() <= 16);
            for (index, value) in predicted.iter().enumerate() {
                assert_eq!(value.ip(), address.ip());
                assert!((1024..=65535).contains(&value.port()));
                assert!(!predicted[..index].contains(value));
            }
        }
    }
}
