//! Public action UUIDv7 helpers with a random field and shared byte layout.
pub fn uuidv7() -> String {
    crate::db::identifiers::random_uuidv7().to_string()
}
pub fn new_action_id() -> String {
    uuidv7()
}
