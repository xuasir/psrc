mod error;
mod in_memory;
mod library;
mod migration;
mod persistent;
mod repository;
mod seed;
mod state;

pub use error::HostRepoError;
pub use in_memory::InMemoryHostRepository;
pub use library::HostLibrary;
pub use migration::migrate_legacy_demo_snapshot;
pub use persistent::{HostStorage, PersistentHostRepository};
pub use repository::HostRepository;
pub use state::HostPreferences;

#[cfg(test)]
mod tests;
