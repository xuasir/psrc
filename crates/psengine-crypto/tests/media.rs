use psengine_crypto::*;

fn fixtures() -> serde_json::Value {
    serde_json::from_str(include_str!("vectors/media.json")).unwrap()
}
fn hex(value: &serde_json::Value) -> Vec<u8> {
    let text = value.as_str().unwrap();
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}
fn cipher() -> MediaCipher {
    MediaCipher::new(
        MediaDirection::HostToClient,
        &std::array::from_fn(|i| i as u8),
        &std::array::from_fn(|i| i as u8),
    )
}

#[test]
fn ecdh_public_authentication_and_shared_secret_match_reference() {
    for row in fixtures()["ecdh"].as_array().unwrap() {
        let private = hex(&row["private"]).try_into().unwrap();
        let handshake = hex(&row["handshake"]).try_into().unwrap();
        let exchange = MediaKeyExchange::from_private_key(&private).unwrap();
        let offer = exchange.offer(&handshake);
        assert_eq!(offer.public_key.as_slice(), hex(&row["public"]));
        assert_eq!(offer.authentication.as_slice(), hex(&row["authentication"]));
        let shared = exchange
            .derive_shared(
                &hex(&row["peerPublic"]),
                &hex(&row["peerAuthentication"]),
                &handshake,
                PeerKeyAuthentication::VerifyHmac,
            )
            .unwrap();
        assert_eq!(shared.as_slice(), hex(&row["shared"]));
    }
}

#[test]
fn ecdh_rejects_invalid_points_scalars_and_authentication() {
    let fixture = fixtures();
    let row = &fixture["ecdh"][0];
    let private = hex(&row["private"]).try_into().unwrap();
    let handshake = hex(&row["handshake"]).try_into().unwrap();
    let exchange = MediaKeyExchange::from_private_key(&private).unwrap();
    assert!(MediaKeyExchange::from_private_key(&[0; 32]).is_err());
    assert!(MediaKeyExchange::from_private_key(&[255; 32]).is_err());
    let key = hex(&row["peerPublic"]);
    let authentication = hex(&row["peerAuthentication"]);
    for point in [vec![], vec![4; 64], vec![2; 33], {
        let mut p = vec![0; 65];
        p[0] = 4;
        p
    }] {
        assert!(exchange
            .derive_shared(
                &point,
                &authentication,
                &handshake,
                PeerKeyAuthentication::HandshakeAccepted
            )
            .is_err());
    }
    let mut bad = authentication.clone();
    bad[0] ^= 1;
    assert!(exchange
        .derive_shared(&key, &bad, &handshake, PeerKeyAuthentication::VerifyHmac)
        .is_err());
    assert!(exchange
        .derive_shared(
            &key,
            &bad[..31],
            &handshake,
            PeerKeyAuthentication::HandshakeAccepted
        )
        .is_err());
    assert_eq!(
        exchange
            .derive_shared(
                &key,
                &bad,
                &handshake,
                PeerKeyAuthentication::HandshakeAccepted
            )
            .unwrap()
            .as_slice(),
        hex(&row["shared"])
    );
    let a = MediaKeyExchange::random().unwrap();
    let b = MediaKeyExchange::random().unwrap();
    let handshake = random_media_handshake_key().unwrap();
    let ao = a.offer(&handshake);
    let bo = b.offer(&handshake);
    assert_eq!(
        a.derive_shared(
            &bo.public_key,
            &bo.authentication,
            &handshake,
            PeerKeyAuthentication::VerifyHmac
        )
        .unwrap(),
        b.derive_shared(
            &ao.public_key,
            &ao.authentication,
            &handshake,
            PeerKeyAuthentication::VerifyHmac
        )
        .unwrap()
    );
}

#[test]
fn media_encryption_gmac_and_rotation_match_reference_in_both_directions() {
    for row in fixtures()["media"].as_array().unwrap() {
        let direction = if row["direction"] == 2 {
            MediaDirection::ClientToHost
        } else {
            MediaDirection::HostToClient
        };
        let cipher = MediaCipher::new(
            direction,
            &hex(&row["handshake"]).try_into().unwrap(),
            &hex(&row["shared"]).try_into().unwrap(),
        );
        let position = row["position"].as_u64().unwrap();
        let plain = hex(&row["plain"]);
        let expected = hex(&row["ciphertext"]);
        let tag = hex(&row["tag"]);
        let mut data = plain.clone();
        cipher.apply_at(position, &mut data).unwrap();
        assert_eq!(data, expected);
        assert_eq!(cipher.gmac_at(position, &data).unwrap().as_slice(), tag);
        let verified = cipher
            .open_packet(position, &expected, &mut data, &tag)
            .unwrap();
        assert_eq!(verified.value(), position);
        assert_eq!(data, plain);
    }
}

#[test]
fn authentication_failure_and_invalid_spans_preserve_ciphertext() {
    let cipher = cipher();
    let mut bytes = vec![1, 2, 3, 4];
    cipher.apply_at(45001, &mut bytes).unwrap();
    let packet = bytes.clone();
    let tag = cipher.gmac_at(45001, &packet).unwrap();
    let mut damaged = tag;
    damaged[0] ^= 1;
    assert!(cipher
        .open_packet(45001, &packet, &mut bytes, &damaged)
        .is_err());
    assert_eq!(bytes, packet);
    let mut tampered = packet.clone();
    tampered[1] ^= 1;
    assert!(cipher
        .open_packet(45001, &tampered, &mut bytes, &tag)
        .is_err());
    assert_eq!(bytes, packet);
    assert!(cipher.verify_at(45001, &packet, &tag[..3]).is_err());
    assert!(cipher.apply_at(u64::MAX, &mut bytes).is_err());
    assert_eq!(bytes, packet);
    let mut oversized = vec![5; MEDIA_PACKET_MAX_SIZE + 1];
    assert!(cipher.apply_at(0, &mut oversized).is_err());
    assert!(oversized.iter().all(|b| *b == 5));
}

#[test]
fn random_access_matches_continuous_stream_across_block_boundaries() {
    let cipher = cipher();
    let mut full: Vec<_> = (0..97).collect();
    let mut pieces = full.clone();
    cipher.apply_at(17, &mut full).unwrap();
    for (start, end) in [(0, 1), (1, 16), (16, 53), (53, 97)] {
        cipher
            .apply_at(17 + start as u64, &mut pieces[start..end])
            .unwrap();
    }
    assert_eq!(full, pieces);
    cipher.apply_at(17, &mut pieces).unwrap();
    assert_eq!(pieces, (0..97).collect::<Vec<_>>());
    let opposite = MediaCipher::new(
        MediaDirection::ClientToHost,
        &std::array::from_fn(|i| i as u8),
        &std::array::from_fn(|i| i as u8),
    );
    assert_ne!(
        cipher.gmac_at(0, &[1, 2, 3]).unwrap(),
        opposite.gmac_at(0, &[1, 2, 3]).unwrap()
    );
}

#[test]
fn position_candidates_match_reference_without_committing_unverified_data() {
    let cipher = cipher();
    for row in fixtures()["positions"].as_array().unwrap() {
        let previous = row["previous"].as_u64().unwrap();
        let low = row["low"].as_u64().unwrap() as u32;
        let mut state = MediaKeyPosition::default();
        let tag = cipher.gmac_at(previous, &[]).unwrap();
        state.commit(&cipher.verify_at(previous, &[], &tag).unwrap());
        let candidate = state.candidate(low);
        if low.wrapping_sub(previous as u32) == 0x8000_0000 {
            assert!(matches!(candidate, Err(CryptoError::AmbiguousKeyPosition)));
        } else {
            assert_eq!(candidate.unwrap(), row["candidate"].as_u64().unwrap());
        }
        assert_eq!(state.committed(), row["unchanged"].as_u64().unwrap());
    }
}

#[test]
fn authenticated_wrap_and_old_packets_keep_high_water_with_overflow_checks() {
    let cipher = cipher();
    let mut state = MediaKeyPosition::default();
    let packet = [1, 2, 3];
    let prior = 0xfffffff0;
    let tag = cipher.gmac_at(prior, &packet).unwrap();
    state.commit(&cipher.verify_at(prior, &packet, &tag).unwrap());
    let position = 0x100000010;
    let tag = cipher.gmac_at(position, &packet).unwrap();
    assert_eq!(
        state
            .authenticate_low(&cipher, 16, &packet, &tag)
            .unwrap()
            .value(),
        position
    );
    let bad = [0; 4];
    assert!(state.authenticate_low(&cipher, 32, &packet, &bad).is_err());
    assert_eq!(state.committed(), position);
    let old = 0xffffffe0;
    let tag = cipher.gmac_at(old, &packet).unwrap();
    assert_eq!(
        state
            .authenticate_low(&cipher, old as u32, &packet, &tag)
            .unwrap()
            .value(),
        old
    );
    assert_eq!(state.committed(), position);
    let last = u64::MAX - 15;
    let tag = cipher.gmac_at(last, &[]).unwrap();
    state.commit(&cipher.verify_at(last, &[], &tag).unwrap());
    assert!(matches!(
        state.candidate(16),
        Err(CryptoError::KeyPositionOverflow)
    ));
    assert_eq!(MediaKeyPosition::default().committed(), 0);
}
