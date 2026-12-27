pub mod bundle_web;
pub mod copy_shell_integration;
pub mod embed_shell_integration;
pub mod matrix_stack_cli;
pub mod packaging;

pub fn gateway_workspace_root() -> &'static std::path::Path {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
}
