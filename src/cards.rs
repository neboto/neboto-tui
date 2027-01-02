//! Info cards (`i`): a short page per sub-tab on what the service is, its
//! key ideas, what neboto shows of it and where the AWS docs explain the
//! rest. The text is Markdown in `docs/cards/` (its README is the format),
//! built into the binary; this module maps sub-tabs to cards and parses
//! the small Markdown subset into [`Block`]s. The popup is
//! `src/ui/widgets/info_card.rs`. A card is text only: nothing is fetched,
//! and its links are opened or copied only on a key press.
//!
//! Ported from nebaz (`src/cards.rs`, nebaz PR #216). Every service has a
//! card: most one per service, covering all its tabs, and a few tabs
//! (security groups, IAM roles and policies, ECS, Organizations policies)
//! their own. `every_service_and_tab_has_one_card` holds that.

use crate::app::{Ec2View, EcsView, IamView, JumpView, OrgView, VpcView};
use crate::aws::service::ServiceType;
use std::cell::Cell;

pub struct Card {
    /// The popup's title: the tab (or tabs) the card is about.
    pub label: &'static str,
    /// Whether the card is about this place. A sub-tab service matches on
    /// its view; a single-list service (Cost) on the service alone.
    pub at: fn(ServiceType, &JumpView) -> bool,
    pub source: &'static str,
}

pub static CARDS: &[Card] = &[
    Card {
        label: "Security Groups",
        at: |_, v| matches!(v, JumpView::Ec2(Ec2View::SecurityGroups) | JumpView::Vpc(VpcView::SecurityGroups)),
        source: include_str!("../docs/cards/security-groups.md"),
    },
    Card {
        label: "IAM Roles · Policies",
        at: |_, v| matches!(v, JumpView::Iam(IamView::Roles | IamView::Policies)),
        source: include_str!("../docs/cards/iam-roles-policies.md"),
    },
    Card {
        label: "ECS",
        at: |_, v| matches!(v, JumpView::Ecs(EcsView::Clusters | EcsView::Services | EcsView::TaskDefinitions | EcsView::Tasks | EcsView::Daemons)),
        source: include_str!("../docs/cards/ecs.md"),
    },
    Card { label: "Cost", at: |s, _| s == ServiceType::Cost, source: include_str!("../docs/cards/cost.md") },
    Card {
        label: "Organization Policies",
        at: |_, v| matches!(v, JumpView::Org(OrgView::Policies)),
        source: include_str!("../docs/cards/org-policies.md"),
    },
    // One card per service for the rest; the four above share a service
    // with a tab card and leave its tabs to it.
    Card {
        label: "EC2",
        at: |s, v| s == ServiceType::EC2 && !matches!(v, JumpView::Ec2(Ec2View::SecurityGroups)),
        source: include_str!("../docs/cards/ec2.md"),
    },
    Card {
        label: "VPC",
        at: |s, v| s == ServiceType::VPC && !matches!(v, JumpView::Vpc(VpcView::SecurityGroups)),
        source: include_str!("../docs/cards/vpc.md"),
    },
    Card {
        label: "IAM",
        at: |s, v| s == ServiceType::IAM && !matches!(v, JumpView::Iam(IamView::Roles | IamView::Policies)),
        source: include_str!("../docs/cards/iam.md"),
    },
    Card {
        label: "Organizations",
        at: |s, v| s == ServiceType::Organizations && !matches!(v, JumpView::Org(OrgView::Policies)),
        source: include_str!("../docs/cards/organizations.md"),
    },
    Card { label: "Lambda", at: |s, _| s == ServiceType::Lambda, source: include_str!("../docs/cards/lambda.md") },
    Card { label: "Auto Scaling", at: |s, _| s == ServiceType::Asg, source: include_str!("../docs/cards/auto-scaling.md") },
    Card { label: "EKS", at: |s, _| s == ServiceType::Eks, source: include_str!("../docs/cards/eks.md") },
    Card { label: "ECR", at: |s, _| s == ServiceType::Ecr, source: include_str!("../docs/cards/ecr.md") },
    Card { label: "Batch", at: |s, _| s == ServiceType::Batch, source: include_str!("../docs/cards/batch.md") },
    Card { label: "Elastic Beanstalk", at: |s, _| s == ServiceType::Beanstalk, source: include_str!("../docs/cards/elastic-beanstalk.md") },
    Card { label: "Load Balancing", at: |s, _| s == ServiceType::Elb, source: include_str!("../docs/cards/load-balancing.md") },
    Card { label: "Step Functions", at: |s, _| s == ServiceType::StepFunctions, source: include_str!("../docs/cards/step-functions.md") },
    Card { label: "WorkSpaces", at: |s, _| s == ServiceType::Workspaces, source: include_str!("../docs/cards/workspaces.md") },
    Card { label: "Transit Gateway", at: |s, _| s == ServiceType::TransitGateway, source: include_str!("../docs/cards/transit-gateway.md") },
    Card { label: "Direct Connect", at: |s, _| s == ServiceType::DirectConnect, source: include_str!("../docs/cards/direct-connect.md") },
    Card { label: "Global Accelerator", at: |s, _| s == ServiceType::GlobalAccelerator, source: include_str!("../docs/cards/global-accelerator.md") },
    Card { label: "Route 53", at: |s, _| s == ServiceType::Route53, source: include_str!("../docs/cards/route53.md") },
    Card { label: "Route 53 Resolver", at: |s, _| s == ServiceType::Route53Resolver, source: include_str!("../docs/cards/route53-resolver.md") },
    Card { label: "Route 53 Profiles", at: |s, _| s == ServiceType::Route53Profiles, source: include_str!("../docs/cards/route53-profiles.md") },
    Card { label: "CloudFront", at: |s, _| s == ServiceType::CloudFront, source: include_str!("../docs/cards/cloudfront.md") },
    Card { label: "Network Firewall", at: |s, _| s == ServiceType::NetworkFirewall, source: include_str!("../docs/cards/network-firewall.md") },
    Card { label: "API Gateway", at: |s, _| s == ServiceType::ApiGateway, source: include_str!("../docs/cards/api-gateway.md") },
    Card { label: "API Portal", at: |s, _| s == ServiceType::ApiPortal, source: include_str!("../docs/cards/api-portal.md") },
    Card { label: "S3", at: |s, _| s == ServiceType::S3, source: include_str!("../docs/cards/s3.md") },
    Card { label: "S3 Files", at: |s, _| s == ServiceType::S3Files, source: include_str!("../docs/cards/s3-files.md") },
    Card { label: "S3 Tables", at: |s, _| s == ServiceType::S3Tables, source: include_str!("../docs/cards/s3-tables.md") },
    Card { label: "EFS", at: |s, _| s == ServiceType::Efs, source: include_str!("../docs/cards/efs.md") },
    Card { label: "FSx", at: |s, _| s == ServiceType::Fsx, source: include_str!("../docs/cards/fsx.md") },
    Card { label: "DynamoDB", at: |s, _| s == ServiceType::DynamoDb, source: include_str!("../docs/cards/dynamodb.md") },
    Card { label: "RDS", at: |s, _| s == ServiceType::RDS, source: include_str!("../docs/cards/rds.md") },
    Card { label: "DocumentDB", at: |s, _| s == ServiceType::DocumentDB, source: include_str!("../docs/cards/documentdb.md") },
    Card { label: "Neptune", at: |s, _| s == ServiceType::Neptune, source: include_str!("../docs/cards/neptune.md") },
    Card { label: "ElastiCache", at: |s, _| s == ServiceType::ElastiCache, source: include_str!("../docs/cards/elasticache.md") },
    Card { label: "OpenSearch", at: |s, _| s == ServiceType::OpenSearch, source: include_str!("../docs/cards/opensearch.md") },
    Card { label: "Redshift", at: |s, _| s == ServiceType::Redshift, source: include_str!("../docs/cards/redshift.md") },
    Card { label: "Backup", at: |s, _| s == ServiceType::Backup, source: include_str!("../docs/cards/backup.md") },
    Card { label: "DataSync", at: |s, _| s == ServiceType::DataSync, source: include_str!("../docs/cards/datasync.md") },
    Card { label: "Transfer Family", at: |s, _| s == ServiceType::Transfer, source: include_str!("../docs/cards/transfer-family.md") },
    Card { label: "IAM Identity Center", at: |s, _| s == ServiceType::IdentityCenter, source: include_str!("../docs/cards/identity-center.md") },
    Card { label: "KMS", at: |s, _| s == ServiceType::Kms, source: include_str!("../docs/cards/kms.md") },
    Card { label: "Secrets Manager", at: |s, _| s == ServiceType::Secrets, source: include_str!("../docs/cards/secrets-manager.md") },
    Card { label: "ACM", at: |s, _| s == ServiceType::Acm, source: include_str!("../docs/cards/acm.md") },
    Card { label: "WAF", at: |s, _| s == ServiceType::Waf, source: include_str!("../docs/cards/waf.md") },
    Card { label: "Firewall Manager", at: |s, _| s == ServiceType::Fms, source: include_str!("../docs/cards/firewall-manager.md") },
    Card { label: "GuardDuty", at: |s, _| s == ServiceType::GuardDuty, source: include_str!("../docs/cards/guardduty.md") },
    Card { label: "Security Hub", at: |s, _| s == ServiceType::SecurityHub, source: include_str!("../docs/cards/security-hub.md") },
    Card { label: "Inspector", at: |s, _| s == ServiceType::Inspector, source: include_str!("../docs/cards/inspector.md") },
    Card { label: "Continuum", at: |s, _| s == ServiceType::Continuum, source: include_str!("../docs/cards/continuum.md") },
    Card { label: "Cognito", at: |s, _| s == ServiceType::Cognito, source: include_str!("../docs/cards/cognito.md") },
    Card { label: "Resource Access Manager", at: |s, _| s == ServiceType::Ram, source: include_str!("../docs/cards/ram.md") },
    Card { label: "Audit", at: |s, _| s == ServiceType::Audit, source: include_str!("../docs/cards/audit.md") },
    Card { label: "CloudTrail", at: |s, _| s == ServiceType::CloudTrail, source: include_str!("../docs/cards/cloudtrail.md") },
    Card { label: "CloudWatch", at: |s, _| s == ServiceType::CloudWatch, source: include_str!("../docs/cards/cloudwatch.md") },
    Card { label: "AWS Config", at: |s, _| s == ServiceType::Config, source: include_str!("../docs/cards/config.md") },
    Card { label: "CloudFormation", at: |s, _| s == ServiceType::CloudFormation, source: include_str!("../docs/cards/cloudformation.md") },
    Card { label: "Systems Manager", at: |s, _| s == ServiceType::Ssm, source: include_str!("../docs/cards/ssm.md") },
    Card { label: "Trusted Advisor", at: |s, _| s == ServiceType::TrustedAdvisor, source: include_str!("../docs/cards/trusted-advisor.md") },
    Card { label: "Service Quotas", at: |s, _| s == ServiceType::ServiceQuotas, source: include_str!("../docs/cards/service-quotas.md") },
    Card { label: "Health", at: |s, _| s == ServiceType::Health, source: include_str!("../docs/cards/health.md") },
    Card { label: "Resource Explorer", at: |s, _| s == ServiceType::ResourceExplorer, source: include_str!("../docs/cards/resource-explorer.md") },
    Card { label: "Resource Groups", at: |s, _| s == ServiceType::ResourceGroups, source: include_str!("../docs/cards/resource-groups.md") },
    Card { label: "Control Tower", at: |s, _| s == ServiceType::ControlTower, source: include_str!("../docs/cards/control-tower.md") },
    Card { label: "Service Catalog", at: |s, _| s == ServiceType::ServiceCatalog, source: include_str!("../docs/cards/service-catalog.md") },
    Card { label: "Synthetics", at: |s, _| s == ServiceType::Synthetics, source: include_str!("../docs/cards/synthetics.md") },
    Card { label: "X-Ray", at: |s, _| s == ServiceType::XRay, source: include_str!("../docs/cards/xray.md") },
    Card { label: "What changed", at: |s, _| s == ServiceType::Changes, source: include_str!("../docs/cards/changes.md") },
    Card { label: "SQS · SNS", at: |s, _| s == ServiceType::Messaging, source: include_str!("../docs/cards/sqs-sns.md") },
    Card { label: "EventBridge", at: |s, _| s == ServiceType::EventBridge, source: include_str!("../docs/cards/eventbridge.md") },
    Card { label: "Kinesis", at: |s, _| s == ServiceType::Kinesis, source: include_str!("../docs/cards/kinesis.md") },
    Card { label: "MSK", at: |s, _| s == ServiceType::Msk, source: include_str!("../docs/cards/msk.md") },
    Card { label: "Amazon MQ", at: |s, _| s == ServiceType::Mq, source: include_str!("../docs/cards/mq.md") },
    Card { label: "SES", at: |s, _| s == ServiceType::Ses, source: include_str!("../docs/cards/ses.md") },
    Card { label: "AppSync", at: |s, _| s == ServiceType::AppSync, source: include_str!("../docs/cards/appsync.md") },
    Card { label: "Athena", at: |s, _| s == ServiceType::Athena, source: include_str!("../docs/cards/athena.md") },
    Card { label: "Glue", at: |s, _| s == ServiceType::Glue, source: include_str!("../docs/cards/glue.md") },
    Card { label: "DMS", at: |s, _| s == ServiceType::Dms, source: include_str!("../docs/cards/dms.md") },
    Card { label: "Developer Tools", at: |s, _| s == ServiceType::Code, source: include_str!("../docs/cards/code.md") },
    Card { label: "Bedrock", at: |s, _| s == ServiceType::Bedrock, source: include_str!("../docs/cards/bedrock.md") },
    Card { label: "AgentCore", at: |s, _| s == ServiceType::AgentCore, source: include_str!("../docs/cards/agentcore.md") },
    Card { label: "AWS Context", at: |s, _| s == ServiceType::Context, source: include_str!("../docs/cards/context.md") },
    Card { label: "Budgets", at: |s, _| s == ServiceType::Budgets, source: include_str!("../docs/cards/budgets.md") },
    Card { label: "Invoices", at: |s, _| s == ServiceType::Invoices, source: include_str!("../docs/cards/invoices.md") },
];

/// The index into [`CARDS`] of the card for this place, if one is written.
pub fn for_place(service: ServiceType, view: &JumpView) -> Option<usize> {
    CARDS.iter().position(|c| (c.at)(service, view))
}

/// The open card: which one, the cursor and selection over its blocks, and
/// the first line on screen (the draw keeps the cursor in view).
pub struct InfoCardState {
    pub card: usize,
    /// The block under the cursor (a paragraph, a bullet, a link).
    pub cursor: usize,
    /// Where `V` started a selection.
    pub anchor: Option<usize>,
    pub scroll: Cell<u16>,
}

impl InfoCardState {
    pub fn new(card: usize) -> Self {
        Self { card, cursor: 0, anchor: None, scroll: Cell::new(0) }
    }

    pub fn card(&self) -> &'static Card {
        &CARDS[self.card]
    }

    /// The selected blocks, or the cursor's alone.
    pub fn range(&self) -> (usize, usize) {
        let a = self.anchor.unwrap_or(self.cursor);
        (a.min(self.cursor), a.max(self.cursor))
    }
}

/// One piece of a card, in reading order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Title(String),
    Heading(String),
    Paragraph(String),
    Bullet(String),
    /// A `- Label: https://…` line, numbered in the card's order.
    Link { n: usize, label: String, url: String },
}

impl Card {
    /// The card as blocks. A paragraph's lines join with spaces; a bullet
    /// whose text is `Label: https://…` is a link.
    pub fn blocks(&self) -> Vec<Block> {
        let mut out = Vec::new();
        let mut para: Vec<&str> = Vec::new();
        let mut links = 0;
        let flush = |para: &mut Vec<&str>, out: &mut Vec<Block>| {
            if !para.is_empty() {
                out.push(Block::Paragraph(para.join(" ")));
                para.clear();
            }
        };
        for line in self.source.lines().map(str::trim_end) {
            if line.trim().is_empty() {
                flush(&mut para, &mut out);
            } else if let Some(t) = line.strip_prefix("## ") {
                flush(&mut para, &mut out);
                out.push(Block::Heading(t.trim().to_string()));
            } else if let Some(t) = line.strip_prefix("# ") {
                flush(&mut para, &mut out);
                out.push(Block::Title(t.trim().to_string()));
            } else if let Some(t) = line.strip_prefix("- ") {
                flush(&mut para, &mut out);
                match t.split_once(": https://") {
                    Some((label, rest)) => {
                        links += 1;
                        out.push(Block::Link {
                            n: links,
                            label: label.trim().to_string(),
                            url: format!("https://{}", rest.trim()),
                        });
                    }
                    None => out.push(Block::Bullet(t.trim().to_string())),
                }
            } else {
                para.push(line.trim());
            }
        }
        flush(&mut para, &mut out);
        out
    }

    /// Blocks `lo..=hi` as plain text for the clipboard: the card's own
    /// Markdown minus the `**`, a blank line before each heading and
    /// paragraph, so a pasted range reads as it does on screen.
    pub fn text_of(&self, lo: usize, hi: usize) -> String {
        let mut out = String::new();
        for (i, b) in self.blocks().iter().enumerate().skip(lo).take(hi.saturating_sub(lo) + 1) {
            let (gap, line) = match b {
                Block::Title(t) => (false, t.clone()),
                Block::Heading(h) => (true, h.clone()),
                Block::Paragraph(p) => (true, p.replace("**", "")),
                Block::Bullet(t) => (false, format!("- {}", t.replace("**", ""))),
                Block::Link { label, url, .. } => (false, format!("- {}: {}", label, url)),
            };
            if i > lo {
                out.push_str(if gap { "\n\n" } else { "\n" });
            }
            out.push_str(&line);
        }
        out
    }

    /// The URL of link `n` (1-based).
    pub fn link(&self, n: usize) -> Option<String> {
        self.blocks().into_iter().find_map(|b| match b {
            Block::Link { n: k, url, .. } if k == n => Some(url),
            _ => None,
        })
    }
}

/// `text` as words, each a run of `(bold, piece)` segments: `**` toggles
/// emphasis without breaking a word, so `**Ingress**:` stays one word.
pub fn styled_words(text: &str) -> Vec<Vec<(bool, String)>> {
    let mut words = Vec::new();
    let mut word: Vec<(bool, String)> = Vec::new();
    let mut bold = false;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix("**") {
            bold = !bold;
            rest = after;
            continue;
        }
        rest = &rest[c.len_utf8()..];
        if c.is_whitespace() {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            continue;
        }
        match word.last_mut() {
            Some((b, piece)) if *b == bold => piece.push(c),
            _ => word.push((bold, c.to_string())),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_card_has_a_title_the_three_parts_and_aws_links() {
        for card in CARDS {
            let blocks = card.blocks();
            assert!(matches!(blocks.first(), Some(Block::Title(_))), "{}: starts with a # title", card.label);
            let headings: Vec<&str> = blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Heading(h) => Some(h.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(headings, ["Key ideas", "In neboto", "Learn more"], "{}", card.label);
            let links: Vec<&str> = blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Link { url, .. } => Some(url.as_str()),
                    _ => None,
                })
                .collect();
            assert!(!links.is_empty() && links.len() <= 9, "{}: 1 to 9 links (keys 1–9 copy them)", card.label);
            assert!(
                links.iter().all(|u| u.starts_with("https://docs.aws.amazon.com/")),
                "{}: links go to the AWS docs",
                card.label
            );
        }
    }

    #[test]
    fn cards_use_only_the_markdown_the_popup_draws() {
        // No inline code, links or images: the popup would print the marks.
        for card in CARDS {
            for mark in ["`", "](", "<"] {
                assert!(!card.source.contains(mark), "{}: {mark:?} isn't part of the card format", card.label);
            }
        }
    }

    #[test]
    fn each_place_has_one_card() {
        let places: &[(ServiceType, JumpView)] = &[
            (ServiceType::EC2, JumpView::Ec2(Ec2View::SecurityGroups)),
            (ServiceType::IAM, JumpView::Iam(IamView::Roles)),
            (ServiceType::IAM, JumpView::Iam(IamView::Policies)),
            (ServiceType::ECS, JumpView::Ecs(EcsView::Tasks)),
            (ServiceType::Cost, JumpView::None),
            (ServiceType::Organizations, JumpView::Org(OrgView::Policies)),
        ];
        for (s, v) in places {
            let n = CARDS.iter().filter(|c| (c.at)(*s, v)).count();
            assert_eq!(n, 1, "{s:?} {v:?}");
        }
    }

    #[test]
    fn a_card_parses_into_blocks_and_numbers_its_links() {
        let card = Card {
            label: "T",
            at: |_, _| false,
            source: "# T\n\nOne line\nand the next.\n\n## Key ideas\n\n- **A**: b\n\n## Learn more\n\n- Overview: https://docs.aws.amazon.com/x\n- More: https://docs.aws.amazon.com/y\n",
        };
        assert_eq!(
            card.blocks(),
            [
                Block::Title("T".into()),
                Block::Paragraph("One line and the next.".into()),
                Block::Heading("Key ideas".into()),
                Block::Bullet("**A**: b".into()),
                Block::Heading("Learn more".into()),
                Block::Link { n: 1, label: "Overview".into(), url: "https://docs.aws.amazon.com/x".into() },
                Block::Link { n: 2, label: "More".into(), url: "https://docs.aws.amazon.com/y".into() },
            ]
        );
        assert_eq!(card.link(2).as_deref(), Some("https://docs.aws.amazon.com/y"));
        assert_eq!(card.link(3), None);
        assert_eq!(card.text_of(2, 3), "Key ideas\n- A: b");
        assert_eq!(card.text_of(0, 1), "T\n\nOne line and the next.");
        assert_eq!(card.text_of(5, 5), "- Overview: https://docs.aws.amazon.com/x");
        assert_eq!(
            styled_words("**Ingress**: in"),
            [vec![(true, "Ingress".to_string()), (false, ":".to_string())], vec![(false, "in".to_string())]]
        );
    }
}
