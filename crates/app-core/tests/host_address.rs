use app_core::HostAddress;

#[test]
fn addresses_are_validated_and_normalized() {
    for (input, expected) in [
        (" 192.168.1.12 ", "192.168.1.12"),
        ("PS5.Local.", "ps5.local"),
        ("[2001:db8::1]", "2001:db8::1"),
        ("[fe80::1%en0]", "fe80::1%en0"),
    ] {
        assert_eq!(HostAddress::parse(input).unwrap().as_str(), expected);
    }
    for input in [
        "",
        "http://ps5",
        "ps5:9295",
        "[::1]:9295",
        "fe80::1",
        "fe80::1%",
        "::",
        "0.0.0.0",
        "255.255.255.255",
        "224.0.0.1",
        "ff02::1",
        "192.168.1.999",
        "-ps5",
        "ps5..local",
        "a/b",
        "ps5\r\nHost: evil",
        "主机.local",
    ] {
        assert!(HostAddress::parse(input).is_err(), "{input:?}");
    }
}
