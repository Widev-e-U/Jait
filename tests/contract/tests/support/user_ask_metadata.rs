use serde_json::Value;

pub fn assert_shared_metadata(native: &Value, mut reference: Value) {
    // The Rust tool does not yet support team-room delivery. Do not advertise
    // roomId until the native resolver enforces room membership and ownership.
    let room = reference["parameters"]["properties"]
        .as_object_mut()
        .unwrap()
        .remove("roomId")
        .unwrap();
    assert_eq!(room["type"], "string");
    assert_eq!(*native, reference);
}
