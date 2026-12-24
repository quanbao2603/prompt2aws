//! Unit tests for the pure-Rust Mermaid importer.

use p2a_catalog::CatalogRegistry;

use super::{import_mermaid, MermaidImportOptions};

#[test]
fn imports_flowchart_with_subgraphs_and_matches_aws_catalog(
) -> Result<(), Box<dyn std::error::Error>> {
    let reg = CatalogRegistry::from_embedded()?;
    let src = r#"
flowchart LR
  subgraph VPC1 [Production VPC]
    subgraph PubSub [Public Subnet]
      ALB[Application Load Balancer]
      WAF[AWS WAF]
    end
    subgraph PrivSub [Private Subnet]
      LMB[AWS Lambda]
      DDB[Amazon DynamoDB]
    end
  end
  Users[Users] --> CF[Amazon CloudFront] --> ALB
  WAF -.-> CF
  ALB -->|invoke| LMB
  LMB --> DDB
"#;
    let out = import_mermaid(src, &reg, &MermaidImportOptions::default())?;
    assert!(out.requires_approval);
    assert_eq!(out.summary.containers_mapped, 3);
    assert_eq!(out.summary.nodes_mapped, 6);
    assert_eq!(out.summary.edges_mapped, 5);
    let page = &out.document.pages[0];
    let lambda = page
        .topology
        .nodes
        .iter()
        .find(|n| n.label.contains("Lambda"))
        .ok_or("lambda node missing")?;
    assert!(lambda.catalog_ref.is_some());
    assert_eq!(lambda.parent.as_deref(), Some("PrivSub"));
    let dashed_edge = page
        .topology
        .edges
        .iter()
        .find(|e| e.style.as_ref().is_some_and(|s| s.dashed));
    assert!(dashed_edge.is_some());
    Ok(())
}

#[test]
fn imports_chained_arrows_with_inline_and_pipe_labels() -> Result<(), Box<dyn std::error::Error>> {
    let reg = CatalogRegistry::from_embedded()?;
    let src = "flowchart LR\n  Users[Users] -- HTTPS --> CF[Amazon CloudFront] --> ALB[Application Load Balancer]\n  ALB -.->|async| SQS[Amazon SQS]\n";
    let out = import_mermaid(src, &reg, &MermaidImportOptions::default())?;
    assert_eq!(out.summary.nodes_mapped, 4);
    assert_eq!(out.summary.edges_mapped, 3);
    let page = &out.document.pages[0];
    assert_eq!(page.topology.edges[0].label.as_deref(), Some("HTTPS"));
    assert_eq!(page.topology.edges[1].label, None);
    assert_eq!(page.topology.edges[2].label.as_deref(), Some("async"));
    Ok(())
}

#[test]
fn imports_sequence_diagram_and_errors_on_empty() -> Result<(), Box<dyn std::error::Error>> {
    let reg = CatalogRegistry::from_embedded()?;
    let src = "sequenceDiagram\nactor User\nparticipant API as API Gateway\nparticipant L as AWS Lambda\nUser->>API: GET /orders\nAPI->>L: invoke\nL-->>API: 200 OK\n";
    let out = import_mermaid(src, &reg, &MermaidImportOptions::default())?;
    assert_eq!(out.summary.nodes_mapped, 3);
    assert_eq!(out.summary.edges_mapped, 3);
    assert!(import_mermaid("   ", &reg, &MermaidImportOptions::default()).is_err());
    Ok(())
}
