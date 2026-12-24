//! Reliability pillar rules (`REL-*`).

pub mod compute_db;
pub mod dynamodb;
pub mod edge_containers;
pub mod eventbridge;
pub mod lambda;

pub use compute_db::{
    DatabaseBackupRetentionRule, MultiAzDatabaseRule, SingleAzNatGatewayRule,
    SingleInstanceComputeRule,
};
pub use dynamodb::DynamoDbPitrRule;
pub use edge_containers::{ApiGatewayThrottlingRule, EcsMultiAzRule, EksMultiAzRule};
pub use eventbridge::EventBridgeDeliveryRule;
pub use lambda::LambdaFailureHandlingRule;
