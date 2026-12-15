//! Where spot keeps its files. Setting SPOT_HOME puts everything in one other
//! folder, for trying out a build without touching the real library.

use std::path::PathBuf;

fn home(name: &str) -> Option<PathBuf> {
    std::env::var_os("SPOT_HOME").filter(|v| !v.is_empty()).map(|v| PathBuf::from(v).join(name))
}

pub fn config_dir() -> Option<PathBuf> {
    home("config").or_else(dirs::config_dir)
}

pub fn data_local_dir() -> Option<PathBuf> {
    home("local").or_else(dirs::data_local_dir)
}

pub fn cache_dir() -> Option<PathBuf> {
    home("cache").or_else(dirs::cache_dir)
}
