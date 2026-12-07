use super::*;

#[test]
fn document_boundaries_entities_and_prefixes_are_validated() {
    for bytes in [
        b"junk<root/>".as_slice(),
        b"<root/>junk",
        b"<root/><![CDATA[ ]]>",
        b"<root/><other/>",
        b"<root><child></root>",
        b"<root>",
        b"<p:root/>",
        b"<root>&unknown;</root>",
        b"<root>&#x110000;</root>",
        b"<!DOCTYPE root><root/>",
        b"<root/>&amp;",
    ] {
        assert!(
            matches!(parse(bytes), Err(RemoteError::Invalid(_))),
            "{bytes:?}"
        );
    }
    let nodes = parse(
        b"<?xml version='1.0'?> \r\n<root><value><![CDATA[A]]>&amp;&#66;&#x43;</value></root>\t",
    )
    .unwrap();
    assert_eq!(child(&nodes, 0, "value").unwrap(), "A&BC");
}

#[test]
fn byte_node_and_depth_budgets_keep_the_exact_boundary() {
    let document = format!("<root>{}</root>", " ".repeat(65536 - 13));
    assert!(parse(document.as_bytes()).is_ok());
    assert!(matches!(
        parse(format!("{document} ").as_bytes()),
        Err(RemoteError::ReceiveWindow)
    ));
    assert!(parse(format!("<root>{}</root>", "<child/>".repeat(1023)).as_bytes()).is_ok());
    assert!(matches!(
        parse(format!("<root>{}</root>", "<child/>".repeat(1024)).as_bytes()),
        Err(RemoteError::ReceiveWindow)
    ));
    assert!(parse(format!("{}{}", "<n>".repeat(32), "</n>".repeat(32)).as_bytes()).is_ok());
    assert!(matches!(
        parse(format!("{}{}", "<n>".repeat(33), "</n>".repeat(33)).as_bytes()),
        Err(RemoteError::ReceiveWindow)
    ));
}

#[test]
fn scalar_fields_reject_duplicate_and_nested_content() {
    for bytes in [
        b"<root><field>1</field><field>2</field></root>".as_slice(),
        b"<root><field>1<nested/>2</field></root>",
    ] {
        let nodes = parse(bytes).unwrap();
        assert!(matches!(
            child(&nodes, 0, "field"),
            Err(RemoteError::Invalid(_))
        ));
    }
    let nodes = parse(b"<root><field>one</field><other><field>two</field></other></root>").unwrap();
    assert_eq!(child(&nodes, 0, "field").unwrap(), "one");
}
