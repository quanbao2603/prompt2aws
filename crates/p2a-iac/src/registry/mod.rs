//! Open-Closed Format Registry for IaC Emitters and Importers (`Wave S3-2`).
//!
//! Decouples `p2a-iac` orchestration (`generate_iac_bundle`, `IacRegistry`) from concrete format
//! implementations (`TerraformHcl`, `TerraformJson`, `CloudFormation`, `CdkTypeScript`).

mod emitters;
mod importers;
pub mod multipage;

use std::collections::BTreeMap;
use std::fmt;

use crate::types::IacError;
use crate::types::{IacBundle, IacSourceFile, IacSourceKind, IacTargetFormat};

pub use emitters::{
    CdkTypeScriptEmitter, CloudFormationEmitter, IacEmitContext, IacFormatEmitter,
    TerraformHclEmitter,
};
pub use importers::{
    CloudFormationImporter, IacFormatImporter, IacImportResult, TerraformHclImporter,
    TerraformJsonImporter,
};

/// Runtime registry of [`IacFormatEmitter`] and [`IacFormatImporter`] plugins.
pub struct IacRegistry {
    emitters: BTreeMap<IacTargetFormat, Box<dyn IacFormatEmitter>>,
    importers: BTreeMap<IacSourceKind, Box<dyn IacFormatImporter>>,
}

impl Default for IacRegistry {
    fn default() -> Self {
        Self::builtin()
    }
}

impl fmt::Debug for IacRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IacRegistry")
            .field("emitters", &self.emitters.keys().collect::<Vec<_>>())
            .field("importers", &self.importers.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl IacRegistry {
    /// Creates an empty [`IacRegistry`] with no built-in emitters or importers.
    pub fn new() -> Self {
        Self {
            emitters: BTreeMap::new(),
            importers: BTreeMap::new(),
        }
    }

    /// Creates an [`IacRegistry`] pre-populated with all built-in emitters and importers.
    pub fn builtin() -> Self {
        let mut reg = Self::new();
        reg.register_emitter(TerraformHclEmitter)
            .register_emitter(CloudFormationEmitter)
            .register_emitter(CdkTypeScriptEmitter)
            .register_importer(TerraformHclImporter)
            .register_importer(TerraformJsonImporter)
            .register_importer(CloudFormationImporter);
        reg
    }

    /// Registers (or replaces) an [`IacFormatEmitter`] keyed by its [`IacFormatEmitter::format`].
    pub fn register_emitter(&mut self, emitter: impl IacFormatEmitter + 'static) -> &mut Self {
        self.emitters.insert(emitter.format(), Box::new(emitter));
        self
    }

    /// Registers (or replaces) an [`IacFormatImporter`] keyed by its [`IacFormatImporter::source_kind`].
    pub fn register_importer(&mut self, importer: impl IacFormatImporter + 'static) -> &mut Self {
        self.importers
            .insert(importer.source_kind(), Box::new(importer));
        self
    }

    /// Looks up a registered emitter for `format`.
    pub fn emitter(&self, format: IacTargetFormat) -> Option<&dyn IacFormatEmitter> {
        self.emitters.get(&format).map(AsRef::as_ref)
    }

    /// Looks up a registered importer for `kind`.
    pub fn importer(&self, kind: IacSourceKind) -> Option<&dyn IacFormatImporter> {
        self.importers.get(&kind).map(AsRef::as_ref)
    }

    /// Finds the first registered importer able to parse every file in `files`.
    pub fn detect_importer(&self, files: &[IacSourceFile]) -> Option<&dyn IacFormatImporter> {
        if files.is_empty() {
            return None;
        }
        self.importers
            .values()
            .find(|imp| files.iter().all(|f| imp.can_parse(&f.path, &f.content)))
            .map(AsRef::as_ref)
    }

    /// Emits an [`IacBundle`] via the registered [`IacFormatEmitter`] for `format`.
    pub fn emit(
        &self,
        format: IacTargetFormat,
        ctx: &IacEmitContext<'_>,
    ) -> Result<IacBundle, IacError> {
        let emitter = self.emitter(format).ok_or_else(|| IacError::InvalidInput {
            reason: format!("no IaC emitter registered for format {format:?}"),
        })?;
        emitter.emit(ctx)
    }

    /// Imports `files` using the registered [`IacFormatImporter`] for `kind`.
    pub fn import(
        &self,
        kind: IacSourceKind,
        files: &[IacSourceFile],
    ) -> Result<IacImportResult, IacError> {
        let importer = self.importer(kind).ok_or_else(|| IacError::InvalidInput {
            reason: format!("no IaC importer registered for source kind {kind:?}"),
        })?;
        importer.import(files)
    }

    /// Detects an importer matching `files` and parses them into an [`IacImportResult`].
    pub fn import_auto(&self, files: &[IacSourceFile]) -> Result<IacImportResult, IacError> {
        let importer = self
            .detect_importer(files)
            .ok_or_else(|| IacError::InvalidInput {
                reason: "unable to detect an IaC importer for the provided source files"
                    .to_string(),
            })?;
        importer.import(files)
    }

    /// Returns all currently registered target output formats.
    pub fn supported_formats(&self) -> Vec<IacTargetFormat> {
        self.emitters.keys().copied().collect()
    }

    /// Returns all currently registered import source kinds.
    pub fn supported_sources(&self) -> Vec<IacSourceKind> {
        self.importers.keys().copied().collect()
    }
}
