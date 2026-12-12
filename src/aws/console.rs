//! Console links for the current partition (#432).
//!
//! Every `Resource::console_url` builds a commercial link
//! (`https://<region>.console.aws.amazon.com/…?region=<region>`), and global
//! services pin theirs to `us-east-1`. China has its own console,
//! `console.amazonaws.cn`, with the same paths, so rather than threading the
//! partition through ~250 builders, [`for_region`] converts a finished URL
//! at the one place links leave neboto (`App::open_url`):
//!
//! - host `[<region>.]console.aws.amazon.com` (or another prefix such as
//!   `s3.`) → `[<cn-region>.]console.amazonaws.cn`;
//! - a commercial region as the host's prefix or a `region=` value → the
//!   current China region (a global service's `us-east-1` link included).
//!
//! Region names elsewhere (a bucket called `us-east-1-logs` in the path, an
//! ARN in the fragment) are left alone. Commercial sessions are unchanged.

use crate::aws::region::{Partition, Region};

const COMMERCIAL_HOST: &str = "console.aws.amazon.com";
const CHINA_HOST: &str = "console.amazonaws.cn";

/// `url` as the console of `current`'s partition would serve it.
pub fn for_region(url: &str, current: Region) -> String {
    if current.partition() != Partition::AwsCn {
        return url.to_string();
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return url.to_string();
    };
    let (host, tail) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let Some(prefix) = host.strip_suffix(COMMERCIAL_HOST) else {
        return url.to_string();
    };
    let prefix = prefix.trim_end_matches('.');
    // A region prefix stays a region prefix: a China one as it is, a
    // commercial one (a global service's `us-east-1`) as the current region.
    // Anything else (`s3.`) has no China equivalent and is dropped.
    let host = match Region::from_str(prefix) {
        Some(r) if r.partition() == Partition::AwsCn => format!("{prefix}.{CHINA_HOST}"),
        Some(_) => format!("{}.{CHINA_HOST}", current.as_str()),
        None => CHINA_HOST.to_string(),
    };
    format!("https://{host}{}", china_region_params(tail, current))
}

fn is_commercial_region(name: &str) -> bool {
    Region::from_str(name).is_some_and(|r| r.partition() == Partition::Aws)
}

/// Every `region=<commercial>` in the query or the fragment's own query
/// (`#/events?region=…`) → the current region. Other parameters untouched.
fn china_region_params(tail: &str, current: Region) -> String {
    let mut out = String::with_capacity(tail.len());
    let mut rest = tail;
    while let Some(i) = rest.find("region=") {
        let starts_param = i == 0 || matches!(rest.as_bytes()[i - 1], b'?' | b'&' | b'#');
        out.push_str(&rest[..i + "region=".len()]);
        rest = &rest[i + "region=".len()..];
        let end = rest.find(['&', '#', '/', ';']).unwrap_or(rest.len());
        if starts_param && is_commercial_region(&rest[..end]) {
            out.push_str(current.as_str());
        } else {
            out.push_str(&rest[..end]);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use Region::*;

    #[test]
    fn commercial_sessions_are_untouched() {
        let u = "https://us-east-1.console.aws.amazon.com/ec2/home?region=us-east-1#Instances:";
        assert_eq!(for_region(u, UsEast1), u);
        assert_eq!(for_region(u, ApSoutheast2), u);
    }

    #[test]
    fn regional_links_move_to_the_china_console() {
        assert_eq!(
            for_region("https://cn-north-1.console.aws.amazon.com/ec2/home?region=cn-north-1#Instances:", CnNorth1),
            "https://cn-north-1.console.amazonaws.cn/ec2/home?region=cn-north-1#Instances:"
        );
    }

    /// Global services pin their links to `us-east-1`; in China that's the
    /// current China region (the console serves the global view there).
    #[test]
    fn pinned_us_east_1_links_follow_the_china_region() {
        assert_eq!(
            for_region("https://us-east-1.console.aws.amazon.com/cloudfront/v4/home?region=us-east-1#/distributions/E1", CnNorthwest1),
            "https://cn-northwest-1.console.amazonaws.cn/cloudfront/v4/home?region=cn-northwest-1#/distributions/E1"
        );
        assert_eq!(
            for_region("https://console.aws.amazon.com/iam/home#/roles/details/Admin", CnNorth1),
            "https://console.amazonaws.cn/iam/home#/roles/details/Admin"
        );
        assert_eq!(
            for_region("https://s3.console.aws.amazon.com/s3/buckets/logs?region=us-east-1", CnNorth1),
            "https://console.amazonaws.cn/s3/buckets/logs?region=cn-north-1"
        );
        assert_eq!(
            for_region("https://us-east-1.console.aws.amazon.com/cloudtrailv2/home?region=us-east-1#/events/abc", CnNorth1),
            "https://cn-north-1.console.amazonaws.cn/cloudtrailv2/home?region=cn-north-1#/events/abc"
        );
    }

    /// Region names that aren't the host prefix or a `region=` value — a
    /// bucket, an ARN, `otherregion=` — stay as they are.
    #[test]
    fn only_the_host_and_region_params_change() {
        assert_eq!(
            for_region(
                "https://cn-north-1.console.aws.amazon.com/s3/buckets/us-east-1-logs?region=cn-north-1&bucketregion=us-east-1#arn:aws-cn:s3:::us-east-1-logs",
                CnNorth1
            ),
            "https://cn-north-1.console.amazonaws.cn/s3/buckets/us-east-1-logs?region=cn-north-1&bucketregion=us-east-1#arn:aws-cn:s3:::us-east-1-logs"
        );
    }

    #[test]
    fn other_links_pass_through() {
        for u in ["https://docs.aws.amazon.com/iam/", "https://example.com/?region=us-east-1", "not a url"] {
            assert_eq!(for_region(u, CnNorth1), u);
        }
    }
}
