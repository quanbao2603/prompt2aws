use super::{
    CatalogMappingMeta, CfnResourceTemplate, CfnStaticProp, DefaultResourceProps,
    HclResourceTemplate,
};

pub(super) const fn meta(
    slug: &'static str,
    entry_id: &'static str,
    category: &'static str,
) -> Option<CatalogMappingMeta> {
    Some(CatalogMappingMeta {
        slug,
        entry_id,
        category,
    })
}

pub(super) const fn props(
    hcl: HclResourceTemplate,
    cfn: CfnResourceTemplate,
) -> DefaultResourceProps {
    DefaultResourceProps {
        hcl,
        cfn,
        cfn_metadata_map: &[],
    }
}

pub(super) const RDS_INSTANCE_PROPS: &[(&str, CfnStaticProp)] = &[
    ("Engine", CfnStaticProp::Str("postgres")),
    ("DBInstanceClass", CfnStaticProp::Str("db.t4g.medium")),
    ("AllocatedStorage", CfnStaticProp::Int(20)),
    ("StorageEncrypted", CfnStaticProp::Bool(true)),
    ("MultiAZ", CfnStaticProp::Bool(true)),
    ("PubliclyAccessible", CfnStaticProp::Bool(false)),
];

pub(super) const RDS_CLUSTER_PROPS: &[(&str, CfnStaticProp)] = &[
    ("Engine", CfnStaticProp::Str("aurora-postgresql")),
    ("StorageEncrypted", CfnStaticProp::Bool(true)),
];

pub(super) const DDB_PROPS: &[(&str, CfnStaticProp)] = &[
    ("BillingMode", CfnStaticProp::Str("PAY_PER_REQUEST")),
    (
        "AttributeDefinitions",
        CfnStaticProp::Json(r#"[{"AttributeName":"id","AttributeType":"S"}]"#),
    ),
    (
        "KeySchema",
        CfnStaticProp::Json(r#"[{"AttributeName":"id","KeyType":"HASH"}]"#),
    ),
    (
        "SSESpecification",
        CfnStaticProp::Json(r#"{"SSEEnabled":true}"#),
    ),
];

pub(super) const S3_PROPS: &[(&str, CfnStaticProp)] = &[
    (
        "PublicAccessBlockConfiguration",
        CfnStaticProp::Json(
            r#"{"BlockPublicAcls":true,"BlockPublicPolicy":true,"IgnorePublicAcls":true,"RestrictPublicBuckets":true}"#,
        ),
    ),
    (
        "BucketEncryption",
        CfnStaticProp::Json(
            r#"{"ServerSideEncryptionConfiguration":[{"ServerSideEncryptionByDefault":{"SSEAlgorithm":"AES256"}}]}"#,
        ),
    ),
];

pub(super) const LAMBDA_PROPS: &[(&str, CfnStaticProp)] = &[
    ("Runtime", CfnStaticProp::Str("provided.al2023")),
    ("Handler", CfnStaticProp::Str("bootstrap")),
];

pub(super) const IAM_ROLE_PROPS: &[(&str, CfnStaticProp)] = &[(
    "AssumeRolePolicyDocument",
    CfnStaticProp::Json(
        r#"{"Version":"2012-10-17","Statement":[{"Effect":"Allow","Principal":{"Service":"ec2.amazonaws.com"},"Action":"sts:AssumeRole"}]}"#,
    ),
)];
