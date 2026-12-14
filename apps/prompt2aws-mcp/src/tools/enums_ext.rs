//! Extended closed-set parameter enums for drift & proposal filters (`M-P1-1`).

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

use super::enums::deser_normalized_str;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CompareSourceKindArg {
    Terraform,
    Tfjson,
    Cloudformation,
}

impl CompareSourceKindArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Terraform => "terraform",
            Self::Tfjson => "tfjson",
            Self::Cloudformation => "cloudformation",
        }
    }
}

impl<'de> Deserialize<'de> for CompareSourceKindArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "terraform" | "hcl" | "terraform_hcl" => Ok(Self::Terraform),
            "tfjson" | "tf_json" | "terraform_json" => Ok(Self::Tfjson),
            "cloudformation" | "cfn" | "cdk" => Ok(Self::Cloudformation),
            other => Err(serde::de::Error::custom(format!(
                "unsupported source_kind '{other}'; expected terraform, tfjson, or cloudformation"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DriftDirectionArg {
    IacToDiagram,
    DiagramToIac,
}

impl DriftDirectionArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IacToDiagram => "iac_to_diagram",
            Self::DiagramToIac => "diagram_to_iac",
        }
    }
}

impl<'de> Deserialize<'de> for DriftDirectionArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "iac_to_diagram" | "iac-to-diagram" => Ok(Self::IacToDiagram),
            "diagram_to_iac" | "diagram-to-iac" => Ok(Self::DiagramToIac),
            other => Err(serde::de::Error::custom(format!(
                "unknown drift direction '{other}'; expected iac_to_diagram or diagram_to_iac"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DriftPolicyArg {
    ManualApprovalMerge,
    DiagramFirst,
    TerraformFirst,
    CloudAccountFirst,
}

impl DriftPolicyArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ManualApprovalMerge => "manual_approval_merge",
            Self::DiagramFirst => "diagram_first",
            Self::TerraformFirst => "terraform_first",
            Self::CloudAccountFirst => "cloud_account_first",
        }
    }
}

impl<'de> Deserialize<'de> for DriftPolicyArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "manual_approval_merge" | "manual" => Ok(Self::ManualApprovalMerge),
            "diagram_first" | "diagram_primary" | "diagram" | "prefer_diagram" => {
                Ok(Self::DiagramFirst)
            }
            "terraform_first" | "iac_primary" | "iac" | "prefer_iac" => Ok(Self::TerraformFirst),
            "cloud_account_first" | "live_readonly_audit" | "audit" => {
                Ok(Self::CloudAccountFirst)
            }
            other => Err(serde::de::Error::custom(format!(
                "unknown drift policy '{other}'; expected manual_approval_merge, diagram_first, terraform_first, or cloud_account_first"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProposalKindFilterArg {
    McpProposal,
    LongSpecPreview,
    McpRestoreRequest,
    McpDeleteRequest,
    DriftSyncProposal,
}

impl ProposalKindFilterArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::McpProposal => "mcp_proposal",
            Self::LongSpecPreview => "long_spec_preview",
            Self::McpRestoreRequest => "mcp_restore_request",
            Self::McpDeleteRequest => "mcp_delete_request",
            Self::DriftSyncProposal => "drift_sync_proposal",
        }
    }
}

impl<'de> Deserialize<'de> for ProposalKindFilterArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "mcp_proposal" => Ok(Self::McpProposal),
            "long_spec_preview" => Ok(Self::LongSpecPreview),
            "mcp_restore_request" => Ok(Self::McpRestoreRequest),
            "mcp_delete_request" => Ok(Self::McpDeleteRequest),
            "drift_sync_proposal" => Ok(Self::DriftSyncProposal),
            other => Err(serde::de::Error::custom(format!(
                "unknown proposal kind '{other}'"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatusFilterArg {
    PendingApproval,
    ApprovedByHuman,
    Committed,
    Applied,
    Rejected,
    Expired,
    Deleted,
}

impl ProposalStatusFilterArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PendingApproval => "pending_approval",
            Self::ApprovedByHuman => "approved_by_human",
            Self::Committed => "committed",
            Self::Applied => "applied",
            Self::Rejected => "rejected",
            Self::Expired => "expired",
            Self::Deleted => "deleted",
        }
    }
}

impl<'de> Deserialize<'de> for ProposalStatusFilterArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match deser_normalized_str(d)?.as_str() {
            "pending_approval" => Ok(Self::PendingApproval),
            "approved_by_human" => Ok(Self::ApprovedByHuman),
            "committed" => Ok(Self::Committed),
            "applied" => Ok(Self::Applied),
            "rejected" => Ok(Self::Rejected),
            "expired" => Ok(Self::Expired),
            "deleted" => Ok(Self::Deleted),
            other => Err(serde::de::Error::custom(format!(
                "unknown proposal status '{other}'"
            ))),
        }
    }
}
