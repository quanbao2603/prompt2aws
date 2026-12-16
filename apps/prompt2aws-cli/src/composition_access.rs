//! Compile-time read/compute access traits and implementation macro for CLI runtimes.
//!
//! Intentionally free of `p2a_infrastructure` imports so `composition.rs` remains the sole
//! composition root allowlisted by Architecture Gate 2.

use std::path::{Path, PathBuf};

use crate::commands::CliFailure;
pub use crate::composition_read_services::CliReadServices;

/// Base read/compute capabilities implemented by ALL typed CLI runtimes.
pub trait CliReadAccess {
    fn catalog_origin(&self) -> &str;
    fn is_quiet(&self) -> bool;
    fn workspace_dir(&self) -> &Path;
    fn canonical_workspace_dir(&self) -> Result<PathBuf, CliFailure>;
    fn read_workspace_rel_bounded(
        &self,
        rel_path: &str,
        max_bytes: usize,
        label: &str,
    ) -> Result<Option<String>, CliFailure>;
    fn read_first_user_config_bounded(
        &self,
        max_bytes: usize,
    ) -> Result<Option<(PathBuf, String)>, CliFailure>;
    fn preflight_output_file(&self, target: &Path) -> Result<PathBuf, CliFailure>;
    fn preflight_output_dir(&self, target: &Path) -> Result<PathBuf, CliFailure>;
    fn read_services(&self) -> CliReadServices<'_>;
}

macro_rules! impl_cli_read_access {
    ($($ty:ty),+ ; $services:ident, $meta:ident) => {
        $(
            impl $crate::composition_access::CliReadAccess for $ty {
                fn catalog_origin(&self) -> &str {
                    &self.$meta.catalog_origin
                }
                fn is_quiet(&self) -> bool {
                    self.$meta.quiet
                }
                fn workspace_dir(&self) -> &std::path::Path {
                    &self.$meta.workspace_dir
                }
                fn canonical_workspace_dir(
                    &self,
                ) -> Result<std::path::PathBuf, $crate::commands::CliFailure> {
                    self.$meta.canonical_workspace_dir()
                }
                fn read_workspace_rel_bounded(
                    &self,
                    rel_path: &str,
                    max_bytes: usize,
                    label: &str,
                ) -> Result<Option<String>, $crate::commands::CliFailure> {
                    $crate::composition_read_services::CliReadServices::new(&self.$services)
                        .read_workspace_rel_bounded(rel_path, max_bytes, label)
                }
                fn read_first_user_config_bounded(
                    &self,
                    max_bytes: usize,
                ) -> Result<Option<(std::path::PathBuf, String)>, $crate::commands::CliFailure> {
                    self.$meta.read_first_user_config_bounded(max_bytes)
                }
                fn preflight_output_file(
                    &self,
                    target: &std::path::Path,
                ) -> Result<std::path::PathBuf, $crate::commands::CliFailure> {
                    self.$meta.preflight_output_file(target)
                }
                fn preflight_output_dir(
                    &self,
                    target: &std::path::Path,
                ) -> Result<std::path::PathBuf, $crate::commands::CliFailure> {
                    self.$meta.preflight_output_dir(target)
                }
                fn read_services(&self) -> $crate::composition_access::CliReadServices<'_> {
                    $crate::composition_read_services::CliReadServices::new(&self.$services)
                }
            }
        )+
    };
}

pub(crate) use impl_cli_read_access;
