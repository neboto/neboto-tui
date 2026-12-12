//! #432: every resource type's console link, opened from a China session,
//! goes to the China console — none left on `console.aws.amazon.com` or
//! pointing at a commercial region. One conversion (`aws::console`) covers
//! the ~250 hand-written `console_url` builders; this walks all of them.

use super::all_mocks;
use crate::app::App;
use crate::aws::region::{Partition, Region};

fn region_params(url: &str) -> Vec<String> {
    url.match_indices("region=")
        .filter(|(i, _)| *i == 0 || matches!(url.as_bytes()[i - 1], b'?' | b'&' | b'#'))
        .map(|(i, m)| {
            let v = &url[i + m.len()..];
            v[..v.find(['&', '#', '/', ';']).unwrap_or(v.len())].to_string()
        })
        .collect()
}

#[test]
fn every_console_link_opens_the_china_console_in_china() {
    let mut checked = 0;
    for (svc, label, resource) in all_mocks() {
        let Some(built) = resource.console_url(Region::CnNorth1.as_str()) else { continue };
        let url = crate::aws::console::for_region(&built, Region::CnNorth1);
        if !built.contains("console.aws.amazon.com") {
            continue; // not an AWS console link (a broker's own web console, say)
        }
        checked += 1;
        let host = url.trim_start_matches("https://").split(['/', '?', '#']).next().unwrap_or_default();
        assert!(
            host == "console.amazonaws.cn" || host.strip_suffix(".console.amazonaws.cn").is_some_and(|r| r.starts_with("cn-")),
            "{svc:?} {label}: host {host} in {url}"
        );
        for r in region_params(&url) {
            if let Some(region) = Region::from_str(&r) {
                assert_eq!(region.partition(), Partition::AwsCn, "{svc:?} {label}: region={r} in {url}");
            }
        }
    }
    assert!(checked >= 150, "only {checked} mocks had console links — the walk lost coverage");
}

/// The conversion happens where links leave neboto: `o` in a China
/// session opens the China console; commercial is untouched.
#[tokio::test]
async fn open_url_converts_for_the_current_partition() {
    let mut app = App::new_for_test().await;
    let link = "https://us-east-1.console.aws.amazon.com/cloudfront/v4/home?region=us-east-1#/distributions/E1";
    app.open_url(link, "");
    assert_eq!(app.last_opened_url.as_deref(), Some(link));
    app.current_region = Region::CnNorthwest1;
    app.open_url(link, "");
    assert_eq!(
        app.last_opened_url.as_deref(),
        Some("https://cn-northwest-1.console.amazonaws.cn/cloudfront/v4/home?region=cn-northwest-1#/distributions/E1")
    );
}
