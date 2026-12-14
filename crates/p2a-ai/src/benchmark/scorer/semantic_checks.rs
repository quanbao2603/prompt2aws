use p2a_schema::model::{Node, NodeKind};

use crate::benchmark::ExpectedNode;

pub(super) fn score_node_pair(p: &Node, e: &ExpectedNode) -> u8 {
    let es = normalize_token(&e.slug);
    let is_non_aws_kind = matches!(e.kind, Some(NodeKind::ExternalSystem | NodeKind::Actor));
    let non_aws_slug =
        es.is_empty() || matches!(es.as_str(), "external" | "external system" | "actor");
    let non_aws_match = is_non_aws_kind
        && (non_aws_slug
            || (p.catalog_ref.is_none()
                && matches!(p.kind, NodeKind::ExternalSystem | NodeKind::Actor)));

    if non_aws_match {
        let p_is_non_aws =
            matches!(p.kind, NodeKind::ExternalSystem | NodeKind::Actor) || p.catalog_ref.is_none();
        if !p_is_non_aws {
            return 0;
        }
        return node_match_score(p, e);
    }

    if es.is_empty() || !node_slugs(p).iter().any(|ps| slug_match(ps, &es)) {
        return 0;
    }
    node_match_score(p, e)
}

fn node_match_score(p: &Node, e: &ExpectedNode) -> u8 {
    let extra = p
        .catalog_ref
        .as_ref()
        .map_or(&[][..], |c| c.aliases.as_slice());
    let p_toks = toks(&p.label, p.subtitle.as_deref(), extra);
    let base = label_score(&p_toks, &e.label, &e.aliases, true);
    let p_sub = p
        .subtitle
        .as_deref()
        .map(normalize_token)
        .filter(|s| !s.is_empty());
    let e_sub = e
        .subtitle
        .as_deref()
        .map(normalize_token)
        .filter(|s| !s.is_empty());

    match e_sub {
        Some(esub) => {
            let p_lbl = normalize_token(&p.label);
            let e_lbl = normalize_token(&e.label);
            let combined = normalize_token(&format!("{e_lbl} {esub}"));
            if p_sub.as_deref() == Some(esub.as_str()) && base > 0 {
                base.saturating_add(10)
            } else if p_lbl == esub || p_lbl == combined || p_toks.contains(&combined) {
                9
            } else if p_sub.is_none() && p_toks.contains(&esub) {
                8
            } else if p_sub
                .as_deref()
                .is_some_and(|ps| ps.contains(&esub) || esub.contains(ps))
                && base > 0
            {
                base.saturating_add(4)
            } else if p_sub.is_none() && base > 0 {
                base.saturating_add(1)
            } else if base > 0 {
                1
            } else {
                0
            }
        }
        None => {
            if p_sub.is_none() && base > 0 {
                base.saturating_add(3)
            } else {
                base
            }
        }
    }
}

pub(super) fn toks(lbl: &str, sub: Option<&str>, extra: &[String]) -> Vec<String> {
    let mut out = vec![normalize_token(lbl)];
    if let Some(s) = sub {
        out.extend([normalize_token(s), normalize_token(&format!("{lbl} {s}"))]);
    }
    out.extend(extra.iter().map(|a| normalize_token(a)));
    out.retain(|s| !s.is_empty());
    out
}

pub(super) fn label_score(toks: &[String], exp_lbl: &str, exp_aliases: &[String], svc: bool) -> u8 {
    let primary = normalize_token(exp_lbl);
    if toks.contains(&primary) {
        return 3;
    }
    let aliases: Vec<_> = exp_aliases.iter().map(|a| normalize_token(a)).collect();
    if toks.iter().any(|t| aliases.contains(t)) {
        return 2;
    }
    let canon = if svc { service_key } else { container_alias };
    canon(&primary)
        .filter(|&ec| toks.iter().any(|t| canon(t) == Some(ec)))
        .map_or(0, |_| 1)
}

pub(super) fn node_slugs(node: &Node) -> Vec<String> {
    let mut out = match node.catalog_ref.as_ref() {
        Some(c) => {
            let mut v = vec![normalize_token(&c.slug)];
            v.extend(c.aliases.iter().map(|a| normalize_token(a)));
            if let Some(t) = c
                .service_entry_id
                .as_deref()
                .and_then(|s| s.rsplit(':').next())
            {
                v.push(normalize_token(t));
            }
            v
        }
        None => vec![
            normalize_token(node.kind.as_str()),
            normalize_token(&node.label),
        ],
    };
    out.retain(|s| !s.is_empty());
    out
}

pub(super) fn normalize_token(raw: &str) -> String {
    let (mut out, mut sp) = (String::with_capacity(raw.len()), true);
    for ch in raw.trim().chars() {
        if ch == '&' {
            if !sp {
                out.push(' ');
            }
            out.push_str("and ");
            sp = true;
        } else if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            sp = false;
        } else if !sp {
            out.push(' ');
            sp = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn strip_aws(norm: &str) -> &str {
    norm.strip_prefix("aws ")
        .or_else(|| norm.strip_prefix("amazon "))
        .unwrap_or(norm)
}

pub(super) fn slug_match(a: &str, b: &str) -> bool {
    !a.is_empty()
        && !b.is_empty()
        && (a == b
            || strip_aws(a) == strip_aws(b)
            || matches!((service_key(a), service_key(b)), (Some(x), Some(y)) if x == y))
}

fn container_alias(norm: &str) -> Option<&'static str> {
    const TABLE: &str = "aws cloud=aws-cloud|aws=aws-cloud|vpc=vpc|virtual private cloud=vpc|virtual private cloud vpc=vpc|public subnet=public-subnet|private subnet=private-subnet|az=az|availability zone=az";
    TABLE
        .split('|')
        .filter_map(|p| p.split_once('='))
        .find(|&(k, _)| k == norm)
        .map(|(_, v)| v)
}

fn service_key(norm: &str) -> Option<&'static str> {
    const TABLE: &str = concat!(
        "s3=s3|s3 bucket=s3|simple storage service=s3|ec2=ec2|elastic compute cloud=ec2|ecs=ecs|elastic container service=ecs|",
        "eks=eks|elastic kubernetes service=eks|ecr=ecr|elastic container registry=ecr|",
        "alb=alb|application load balancer=alb|elastic load balancing application load balancer=alb|elb application load balancer=alb|",
        "nlb=nlb|network load balancer=nlb|elastic load balancing network load balancer=nlb|elb=elb|elastic load balancing=elb|",
        "rds=rds|relational database service=rds|dynamodb=dynamodb|ddb=dynamodb|apigateway=api-gateway|api gateway=api-gateway|",
        "route53=route-53|route 53=route-53|iam=iam|identity and access management=iam|kms=kms|key management service=kms|",
        "sns=sns|simple notification service=sns|sqs=sqs|simple queue service=sqs|opensearch=opensearch|opensearch service=opensearch|",
        "cur=cur|cost and usage report=cur|cost and usage report cur=cur|tools and sdks=aws-sdk|sdk=aws-sdk|",
        "vpc internet gateway=igw|internet gateway=igw|igw=igw|vpc nat gateway=nat|nat gateway=nat|nat=nat|",
        "elastic container registry image=ecr-image|container image=ecr-image|ecr image=ecr-image|users=users|user=users|",
        "quick=quicksight|quicksight=quicksight|quick sight=quicksight|",
        "cw=cloudwatch|cloudwatch=cloudwatch|acm=acm|certificate manager=acm|ssm=ssm|systems manager=ssm|parameter store=parameter-store|",
        "sso=sso|iam identity center=sso|single sign on=sso|dms=dms|database migration service=dms|",
        "firehose=firehose|kinesis data firehose=firehose|asg=auto-scaling|auto scaling=auto-scaling|ec2 auto scaling=auto-scaling|",
        "gamelift=gamelift|gamelift servers=gamelift|gamelift streams=gamelift"
    );
    let key = strip_aws(norm);
    TABLE
        .split('|')
        .filter_map(|p| p.split_once('='))
        .find(|&(k, _)| k == key)
        .map(|(_, v)| v)
}

pub(super) fn has_role_key(node: &Node, keys_csv: &str) -> bool {
    node_slugs(node)
        .into_iter()
        .chain(std::iter::once(normalize_token(&node.label)))
        .any(|t| {
            let k = service_key(&t).map_or_else(|| strip_aws(&t).replace(' ', "-"), str::to_string);
            keys_csv.split(' ').any(|x| x == k)
        })
}
