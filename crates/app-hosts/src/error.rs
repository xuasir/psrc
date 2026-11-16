#[derive(Debug, thiserror::Error)]
pub enum HostRepoError {
    #[error("Host not found: {0}")]
    NotFound(String),
    #[error("Invalid host draft: {0}")]
    InvalidDraft(String),
    #[error("Repository is unavailable")]
    Unavailable,
}
