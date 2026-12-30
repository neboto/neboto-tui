use aws_sdk_ec2::config::Region as SdkRegion;

/// Macro to define AWS regions with their metadata in a single location.
/// This eliminates duplication - adding a new region requires only one line.
///
/// Usage:
/// ```
/// define_regions! {
///     VariantName => "aws-region-id" => "Human Readable Name",
///     ...
/// }
/// ```
macro_rules! define_regions {
    (
        $(
            $variant:ident => $id:expr => $name:expr
        ),* $(,)?
    ) => {
        /// Represents AWS regions supported by the application
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Region {
            $(
                $variant,
            )*
        }

        impl Region {
            /// Get all available regions
            pub fn all() -> Vec<Region> {
                vec![
                    $(
                        Region::$variant,
                    )*
                ]
            }

            /// Get the AWS SDK region string
            pub fn as_str(&self) -> &'static str {
                match self {
                    $(
                        Region::$variant => $id,
                    )*
                }
            }

            /// Get human-readable display name
            pub fn display_name(&self) -> &'static str {
                match self {
                    $(
                        Region::$variant => $name,
                    )*
                }
            }

            /// Convert to AWS SDK Region type
            pub fn to_sdk_region(self) -> SdkRegion {
                SdkRegion::new(self.as_str().to_string())
            }

            /// Parse from AWS SDK region
            pub fn from_sdk_region(sdk_region: &SdkRegion) -> Option<Region> {
                Region::from_str(sdk_region.as_ref())
            }

            /// Parse from string
            pub fn from_str(s: &str) -> Option<Region> {
                match s {
                    $(
                        $id => Some(Region::$variant),
                    )*
                    _ => None,
                }
            }
        }
    };
}

// Single source of truth for all AWS regions
// To add a new region, simply add one line here:
// NewVariant => "aws-region-id" => "Human Readable Name",
define_regions! {
    UsEast1 => "us-east-1" => "US East (N. Virginia)",
    UsEast2 => "us-east-2" => "US East (Ohio)",
    UsWest1 => "us-west-1" => "US West (N. California)",
    UsWest2 => "us-west-2" => "US West (Oregon)",
    ApSoutheast1 => "ap-southeast-1" => "Asia Pacific (Singapore)",
    ApSoutheast2 => "ap-southeast-2" => "Asia Pacific (Sydney)",
    ApSoutheast4 => "ap-southeast-4" => "Asia Pacific (Melbourne)",
    ApSouthEast3 => "ap-southeast-3" => "Asia Pacific (Jakarta)",
    ApEast1 => "ap-east-1" => "Asia Pacific (Hong Kong)",
    ApNortheast1 => "ap-northeast-1" => "Asia Pacific (Tokyo)",
    ApNortheast2 => "ap-northeast-2" => "Asia Pacific (Seoul)",
    ApNortheast3 => "ap-northeast-3" => "Asia Pacific (Osaka)",
    ApSouth1 => "ap-south-1" => "Asia Pacific (Mumbai)",
    ApSouth2 => "ap-south-2" => "Asia Pacific (Hyderabad)",
    ApSoutheast5 => "ap-southeast-5" => "Asia Pacific (Malaysia)",
    ApSoutheast7 => "ap-southeast-7" => "Asia Pacific (Thailand)",
    EuWest1 => "eu-west-1" => "EU West (Ireland)",
    EuWest2 => "eu-west-2" => "EU West (London)",
    EuWest3 => "eu-west-3" => "EU West (Paris)",
    EuNorth1 => "eu-north-1" => "EU North (Stockholm)",
    EuCentral1 => "eu-central-1" => "EU Central (Frankfurt)",
    EuCentral2 => "eu-central-2" => "EU Central (Zurich)",
    EuSouth1 => "eu-south-1" => "EU South (Milan)",
    EuSouth2 => "eu-south-2" => "EU South (Spain)",
    CaCentral1 => "ca-central-1" => "Canada (Central)",
    CaWest1 => "ca-west-1" => "Canada West (Calgary)",
    AfSouth1 => "af-south-1" => "Africa (Cape Town)",
    MeSouth1 => "me-south-1" => "Middle East (Bahrain)",
    MeCentral1 => "me-central-1" => "Middle East (UAE)",
    IlCentral1 => "il-central-1" => "Israel (Tel Aviv)",
    MxCentral1 => "mx-central-1" => "Mexico (Central)",
    CnNorth1 => "cn-north-1" => "China (Beijing)",
    CnNorthwest1 => "cn-northwest-1" => "China (Ningxia)",
    SaEast1 => "sa-east-1" => "South America (São Paulo)",
}

/// The AWS partition a region lives in (#431). Credentials only work inside
/// their own partition: China (`aws-cn`) keys sent to a commercial endpoint
/// fail with `InvalidToken` / `InvalidClientTokenId`, and the other way round.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Partition {
    Aws,
    AwsCn,
}

impl Partition {
    /// The partition id as it appears in ARNs (`arn:aws-cn:…`).
    pub fn id(self) -> &'static str {
        match self {
            Partition::Aws => "aws",
            Partition::AwsCn => "aws-cn",
        }
    }
}

/// A service with one home region per partition rather than per region
/// (#432). The homes are the SDK's own: each crate's generated endpoint
/// tests (`src/config/endpoint.rs`, FIPS/DualStack off) resolve China to
/// these signing regions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Home {
    CostExplorer,
    Budgets,
    Invoicing,
    CloudFront,
    /// WAF's CLOUDFRONT scope (and its CloudWatch metrics). China: assumed
    /// to follow CloudFront's own home — the SDK has no China case for it.
    WafCloudFront,
    Health,
    /// The Support API (Trusted Advisor checks).
    Support,
    /// The newer Trusted Advisor API (organization recommendations).
    TrustedAdvisor,
    GlobalAccelerator,
    /// Where CloudTrail records IAM's global events (IAM's endpoint region).
    IamEvents,
    /// Where CloudTrail records Organizations' events.
    OrgEvents,
}

/// Regional services a partition doesn't offer at all (#432). China's list
/// comes from AWS China's regional services page (amazonaws.cn, updated
/// 2026-02-28) and botocore's `endpoints.json` `aws-cn` partition — none of
/// these appear in either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Regional {
    Bedrock,
    AgentCore,
    Context,
    /// AWS Control Tower, and Control Catalog with it.
    ControlTower,
    CodeArtifact,
}

impl Partition {
    /// Whether this partition offers a regional service (see [`Regional`]).
    pub fn offers(self, _service: Regional) -> bool {
        self == Partition::Aws
    }

    /// The partition of a region **name** from an API or ARN — including
    /// ones neboto has no `Region` variant for.
    pub fn of_region_name(name: &str) -> Partition {
        if name.starts_with("cn-") {
            Partition::AwsCn
        } else {
            Partition::Aws
        }
    }

    /// Where `home` lives in this partition; None when the partition doesn't
    /// offer it (China has no Global Accelerator, Invoicing or Trusted
    /// Advisor API).
    pub fn home(self, home: Home) -> Option<Region> {
        use Home::*;
        match (self, home) {
            (Partition::Aws, GlobalAccelerator) => Some(Region::UsWest2),
            (Partition::Aws, _) => Some(Region::UsEast1),
            (Partition::AwsCn, CostExplorer | Budgets | CloudFront | WafCloudFront | Health | OrgEvents) => {
                Some(Region::CnNorthwest1)
            }
            (Partition::AwsCn, Support | IamEvents) => Some(Region::CnNorth1),
            (Partition::AwsCn, Invoicing | TrustedAdvisor | GlobalAccelerator) => None,
        }
    }

    /// `arn:<partition>:` — for the ARNs neboto builds itself.
    pub fn arn_prefix(self) -> String {
        format!("arn:{}:", self.id())
    }
}

impl Region {
    pub fn partition(self) -> Partition {
        match self {
            Region::CnNorth1 | Region::CnNorthwest1 => Partition::AwsCn,
            _ => Partition::Aws,
        }
    }
}

/// Implement Display trait so we can use {} in format strings
impl std::fmt::Display for Region {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #432: every partition-global service has a commercial home, and the
    /// China homes match the SDK's endpoint tests.
    #[test]
    fn partition_homes() {
        use Home::*;
        let cn = |h| Partition::AwsCn.home(h);
        assert_eq!(cn(CostExplorer), Some(Region::CnNorthwest1));
        assert_eq!(cn(Budgets), Some(Region::CnNorthwest1));
        assert_eq!(cn(CloudFront), Some(Region::CnNorthwest1));
        assert_eq!(cn(Health), Some(Region::CnNorthwest1));
        assert_eq!(cn(OrgEvents), Some(Region::CnNorthwest1));
        assert_eq!(cn(Support), Some(Region::CnNorth1));
        assert_eq!(cn(IamEvents), Some(Region::CnNorth1));
        assert_eq!(cn(GlobalAccelerator), None);
        assert_eq!(cn(Invoicing), None);
        assert_eq!(cn(TrustedAdvisor), None);
        assert_eq!(Partition::Aws.home(GlobalAccelerator), Some(Region::UsWest2));
        assert_eq!(Partition::Aws.home(Budgets), Some(Region::UsEast1));
        assert_eq!(Partition::of_region_name("cn-northwest-1"), Partition::AwsCn);
        assert_eq!(Partition::AwsCn.arn_prefix(), "arn:aws-cn:");
        for r in [Regional::Bedrock, Regional::AgentCore, Regional::ControlTower, Regional::CodeArtifact] {
            assert!(Partition::Aws.offers(r) && !Partition::AwsCn.offers(r), "{r:?}");
        }
    }
}
