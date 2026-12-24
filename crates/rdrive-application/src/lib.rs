mod models;
mod ports;
mod service;

pub use models::*;
pub use ports::*;
pub use service::DriveService;

pub fn name_key(value: &str) -> String {
    rdrive_domain::name_key(value)
}
