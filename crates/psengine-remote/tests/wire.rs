use psengine_remote::rudp::wire::{self, Kind, Packet};
fn decode(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}
#[test]
fn eight_reference_datagrams_match_independent_encoder() {
    let vectors: serde_json::Value =
        serde_json::from_str(include_str!("vectors/rudp.json")).unwrap();
    let control = decode("0000000180040000aa");
    let cases = [
        vec![Packet::init(Kind::Init, 0x1234, 0x01020304, &[]).unwrap()],
        vec![Packet::init(Kind::Cookie, 0x1235, 0x01020304, &[1, 2, 3, 4, 5, 6, 7, 8]).unwrap()],
        Packet::session(0x1236, 0x4321, b"GET /test HTTP/1.1\r\n\r\n").unwrap(),
        vec![Packet::ack(0x1237, 0x4322)],
        vec![Packet::data_packet(0x1237, &control).unwrap()],
        vec![Packet::switch(0x1238, std::array::from_fn(|i| i as u8 * 7))],
        vec![Packet::data_packet(0xffff, &control).unwrap()],
        vec![Packet::ack(0, 0)],
    ];
    for (case, expected) in cases.into_iter().zip(vectors["cases"].as_array().unwrap()) {
        let bytes = decode(expected["hex"].as_str().unwrap());
        assert_eq!(wire::encode(&case).unwrap(), bytes, "{}", expected["name"]);
        assert_eq!(wire::parse(&bytes).unwrap(), case);
        for (packet, part) in case.iter().zip(expected["parts"].as_array().unwrap()) {
            assert_eq!(packet.kind.number() as u64, part["type"].as_u64().unwrap());
            assert_eq!(packet.body.len() as u64, part["size"].as_u64().unwrap());
        }
    }
}
#[test]
fn parser_preserves_unknown_fields_and_rejects_truncation_and_budgets() {
    let packet = Packet {
        flags: 3,
        kind: Kind::Other(0xfefe),
        body: vec![7; wire::MAX_SEGMENT - 8],
    };
    let bytes = wire::encode(&[packet.clone()]).unwrap();
    assert_eq!(wire::parse(&bytes).unwrap(), vec![packet]);
    for n in [0, 1, 7, 8, bytes.len() - 1] {
        assert!(wire::parse(&bytes[..n]).is_err());
    }
    let mut bad = bytes.clone();
    bad[2] ^= 1;
    assert!(wire::parse(&bad).is_err());
    bad = bytes;
    bad[0] = 0xc0;
    bad[1] = 7;
    assert!(wire::parse(&bad).is_err());
    assert!(wire::encode(&vec![Packet::new(Kind::Finish, vec![]); 65]).is_err());
    assert!(wire::encode(&vec![Packet::new(Kind::Other(1), vec![0; 4087]); 17]).is_err());
    assert!(wire::parse(&wire::encode(&[Packet::new(Kind::Data8, vec![0; 8])]).unwrap()).is_ok());
    assert!(Packet::new(Kind::Data8, vec![0; 7]).validate().is_err());
}
