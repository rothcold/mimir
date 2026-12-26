pub mod host_bridge;
pub mod host_state;
pub mod knowledge;
pub mod multi_agent;
pub mod workspace_page;

/// Upgraded workspaces can predate v4 UUID generation.
pub fn valid_workspace_id(id: &str) -> bool {
    (1..=36).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
