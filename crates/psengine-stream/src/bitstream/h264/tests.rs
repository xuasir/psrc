//! 逐格地图以公开 FMO 示例和独立字段夹具核对，避免只验证组数。
use super::*;
#[path = "../../../tests/support/h264.rs"]
mod fixture;
#[test]
fn all_seven_fmo_maps_match_independent_raster_layouts() {
    use fixture::Groups::*;
    let sps = Sps {
        id: 0,
        frame_bits: 4,
        poc: Poc::Lsb(4),
        refs: 4,
        gaps: false,
        frame_only: true,
        mbaff: false,
        width: 4,
        map_units: 16,
        mbs: 16,
        chroma: 1,
        depth: 8,
    };
    let cases: Vec<(fixture::Groups, u32, Vec<u8>)> = vec![
        (
            Runs(vec![1, 2]),
            0,
            vec![0, 1, 1, 0, 1, 1, 0, 1, 1, 0, 1, 1, 0, 1, 1, 0],
        ),
        (
            Dispersed(2),
            0,
            vec![0, 1, 0, 1, 1, 0, 1, 0, 0, 1, 0, 1, 1, 0, 1, 0],
        ),
        (
            Rectangles(vec![(5, 10), (0, 5)]),
            0,
            vec![1, 1, 2, 2, 1, 0, 0, 2, 2, 0, 0, 2, 2, 2, 2, 2],
        ),
        (
            Changing {
                kind: 3,
                direction: false,
                rate: 3,
            },
            2,
            vec![1, 1, 1, 1, 1, 0, 0, 0, 1, 0, 0, 0, 1, 1, 1, 1],
        ),
        (
            Changing {
                kind: 3,
                direction: true,
                rate: 3,
            },
            2,
            vec![1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 1, 1, 1],
        ),
        (
            Changing {
                kind: 4,
                direction: false,
                rate: 3,
            },
            2,
            vec![0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
        ),
        (
            Changing {
                kind: 4,
                direction: true,
                rate: 3,
            },
            2,
            vec![1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0],
        ),
        (
            Changing {
                kind: 5,
                direction: false,
                rate: 3,
            },
            2,
            vec![0, 0, 1, 1, 0, 0, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1],
        ),
        (
            Changing {
                kind: 5,
                direction: true,
                rate: 3,
            },
            2,
            vec![1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 0, 0, 1, 1, 0, 0],
        ),
        (
            Explicit {
                count: 3,
                ids: vec![0, 1, 2, 0, 1, 2, 0, 1, 2, 0, 1, 2, 0, 1, 2, 0],
            },
            0,
            vec![0, 1, 2, 0, 1, 2, 0, 1, 2, 0, 1, 2, 0, 1, 2, 0],
        ),
    ];
    for (groups, cycle, expected) in cases {
        let bytes = fixture::pps(&fixture::Pps {
            groups: Some(groups),
            ..Default::default()
        });
        let pps =
            parameters::pps(&unescape(&bytes[5..]), &BTreeMap::from([(0, sps.clone())])).unwrap();
        assert_eq!(pps.groups.unwrap().map(&sps, cycle).unwrap(), expected);
    }
}
