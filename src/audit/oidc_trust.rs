//! Reads an IAM role's trust policy for **OIDC web-identity** statements and
//! says whether anything limits *which* identity may assume the role (#436).
//!
//! Pure and offline: it parses `IamRole::trust_policy_raw` (already loaded with
//! `ListRoles`), so both the `@audit` check and the role pane's trust summary
//! share one reading of the policy.
//!
//! The per-provider requirements come from IAM's "Identity-provider controls
//! for shared OIDC providers" page
//! (docs.aws.amazon.com/IAM/latest/UserGuide/id_roles_providers_oidc_secure-by-default.html).
//! IAM enforces them only when a role is created or its trust policy edited, so
//! older roles can still be open. Providers the page doesn't list (private
//! issuers, Google, Amazon, Facebook…) accept any claim other than `aud`:
//! `aud` alone names the app, not the identity.

use serde_json::Value;

/// How a provider must be constrained: any one of `claims` (condition-key
/// suffixes after `<issuer>:`) restricts it. `sts:RoleSessionName` is spelled
/// out in full because it isn't issuer-prefixed.
struct ProviderRule {
    /// Issuer as it appears in the provider ARN / condition-key prefix.
    issuer: &'static str,
    claims: &'static [&'static str],
}

/// From the IAM page's table ("Required Claims" column). A provider whose
/// tenancy claim is `aud` is happy with `aud`; that's the only place `aud`
/// counts as a restriction.
static PROVIDERS: &[ProviderRule] = &[
    ProviderRule { issuer: "cognito-identity.amazonaws.com", claims: &["aud"] },
    ProviderRule { issuer: "sts.windows.net/33e01921-4d64-4f8c-a055-5bdaffd5e33d", claims: &["sts:rolesessionname"] },
    ProviderRule { issuer: "agent.buildkite.com", claims: &["sub"] },
    ProviderRule { issuer: "oidc.codefresh.io", claims: &["sub"] },
    ProviderRule { issuer: "studio.datachain.ai/api", claims: &["sub"] },
    ProviderRule { issuer: "token.actions.githubusercontent.com", claims: &["sub", "job_workflow_ref"] },
    ProviderRule { issuer: "oidc-configuration.audit-log.githubusercontent.com", claims: &["sub"] },
    ProviderRule { issuer: "vstoken.actions.githubusercontent.com", claims: &["sub"] },
    ProviderRule { issuer: "gitlab.com", claims: &["sub"] },
    ProviderRule { issuer: "api.pulumi.com/oidc", claims: &["aud"] },
    ProviderRule { issuer: "sandboxes.cloud", claims: &["aud"] },
    ProviderRule { issuer: "scalr.io", claims: &["sub"] },
    ProviderRule { issuer: "tokens.cloud.shisho.dev", claims: &["sub"] },
    ProviderRule { issuer: "app.terraform.io", claims: &["sub"] },
    ProviderRule { issuer: "proidc.upbound.io", claims: &["sub"] },
    ProviderRule { issuer: "oidc.vercel.com", claims: &["aud"] },
    // IBM Turbonomic SaaS: several issuers, all `sub`.
    ProviderRule { issuer: "rh-oidc.s3.us-east-1.amazonaws.com/", claims: &["sub"] },
    ProviderRule { issuer: "oidc.op1.openshiftapps.com/", claims: &["sub"] },
];

/// Claims that name the application, not the caller: never enough for a
/// provider that isn't `aud`-tenanted.
const APP_CLAIMS: &[&str] = &["aud", "oaud", "azp", "iss"];

fn rule_for(issuer: &str) -> Option<&'static ProviderRule> {
    let i = issuer.to_ascii_lowercase();
    PROVIDERS.iter().find(|r| {
        if r.issuer.ends_with('/') {
            i.starts_with(r.issuer)
        } else {
            i == r.issuer
        }
    })
}

/// One condition on a claim (or on `sts:RoleAuthorizedByIdp`) in a statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimCondition {
    /// Claim name without the issuer prefix (`sub`, `aud`, …), lowercased.
    pub claim: String,
    /// The operator as written, e.g. `StringLike`, `ForAnyValue:StringEquals`.
    pub operator: String,
    pub values: Vec<String>,
    /// Whether this condition, on its own, limits who can assume the role.
    pub restricts: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebIdentityTrust {
    /// Issuer, e.g. `token.actions.githubusercontent.com`.
    pub provider: String,
    /// The principal as written (the ARN, or a bare issuer for Cognito etc.).
    pub provider_arn: String,
    /// Conditions on this provider's claims, in policy order.
    pub claims: Vec<ClaimCondition>,
    /// `sts:RoleAuthorizedByIdp` conditions (optional; informational).
    pub authorized_by_idp: Vec<ClaimCondition>,
    /// Why nothing limits the caller; `None` when something does.
    pub open_reason: Option<String>,
}

fn one_or_many(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a.iter().flat_map(one_or_many).collect(),
        Value::Bool(b) => vec![b.to_string()],
        Value::Number(n) => vec![n.to_string()],
        _ => Vec::new(),
    }
}

/// Case-insensitive glob (`*`, `?`) match, for the Action list.
fn glob_ci(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn grants_web_identity(action: Option<&Value>) -> bool {
    action
        .map(one_or_many)
        .unwrap_or_default()
        .iter()
        .any(|a| glob_ci(a, "sts:AssumeRoleWithWebIdentity"))
}

/// A `StringLike` value that matches (almost) anyone: it starts with a
/// wildcard once a bare claim-type prefix is stripped. So `*`, `repo:*`,
/// `repo:*/*` and `repo:*:ref:refs/heads/main` (any repository's main
/// branch) are open, while `repo:org/*` is limited to one owner. Under
/// `StringEquals` a `*` is a literal character, so this only applies to
/// `StringLike` (see `restricts`).
fn wildcard_only(v: &str) -> bool {
    let v = v.trim();
    let lower = v.to_ascii_lowercase();
    let rest = ["repo:", "project_path:", "pipeline:", "organization:", "workspace:", "sub:"]
        .iter()
        .find_map(|p| lower.strip_prefix(p))
        .unwrap_or(&lower);
    rest.is_empty() || rest.starts_with(['*', '?'])
}

/// Split `ForAnyValue:StringLike` / `StringEqualsIfExists` into
/// `(set_qualifier, base operator lowercase, if_exists)`.
fn parse_operator(op: &str) -> (Option<String>, String, bool) {
    let lower = op.to_ascii_lowercase();
    let (qual, base) = match lower.split_once(':') {
        Some((q, b)) if q == "forallvalues" || q == "foranyvalue" => (Some(q.to_string()), b.to_string()),
        _ => (None, lower),
    };
    match base.strip_suffix("ifexists") {
        Some(b) => (qual, b.to_string(), true),
        None => (qual, base, false),
    }
}

/// Does this operator + values, evaluated by IAM, force the claim to match
/// something specific? `IfExists` and `ForAllValues` pass when the claim is
/// missing, negated operators exclude rather than require.
fn restricts(op: &str, values: &[String]) -> bool {
    let (qual, base, if_exists) = parse_operator(op);
    if if_exists || qual.as_deref() == Some("forallvalues") {
        return false;
    }
    if !matches!(base.as_str(), "stringequals" | "stringequalsignorecase" | "stringlike") {
        return false;
    }
    // StringEquals compares literally: `repo:*` there matches only the
    // string `repo:*`, which no token carries — broken, not open.
    !values.is_empty() && (base != "stringlike" || values.iter().all(|v| !wildcard_only(v)))
}

/// Every web-identity statement in the policy, with its verdict.
pub fn analyze(raw: &str) -> Vec<WebIdentityTrust> {
    let decoded = crate::aws::services::iam::percent_decode(raw);
    let Ok(doc) = serde_json::from_str::<Value>(&decoded) else {
        return Vec::new();
    };
    let statements: Vec<&Value> = match doc.get("Statement") {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(s @ Value::Object(_)) => vec![s],
        _ => return Vec::new(),
    };
    let mut out = Vec::new();
    for st in statements {
        if st.get("Effect").and_then(Value::as_str) != Some("Allow") {
            continue;
        }
        if !grants_web_identity(st.get("Action")) {
            continue;
        }
        let Some(principal) = st.get("Principal").and_then(|p| p.get("Federated")) else {
            continue;
        };
        for arn in one_or_many(principal) {
            if arn.to_ascii_lowercase().contains(":saml-provider/") {
                continue;
            }
            out.push(analyze_statement(&arn, st.get("Condition")));
        }
    }
    out
}

fn analyze_statement(arn: &str, condition: Option<&Value>) -> WebIdentityTrust {
    let provider = match arn.split_once("oidc-provider/") {
        Some((_, rest)) => rest.to_string(),
        None => arn.to_string(),
    };
    let prefix = format!("{}:", provider.to_ascii_lowercase());
    let rule = rule_for(&provider);

    let mut claims = Vec::new();
    let mut authorized_by_idp = Vec::new();
    if let Some(Value::Object(ops)) = condition {
        for (op, keys) in ops {
            let Value::Object(keys) = keys else { continue };
            for (key, val) in keys {
                let k = key.to_ascii_lowercase();
                let values = one_or_many(val);
                if k == "sts:roleauthorizedbyidp" {
                    authorized_by_idp.push(ClaimCondition {
                        claim: k,
                        operator: op.clone(),
                        restricts: restricts(op, &values),
                        values,
                    });
                } else if let Some(claim) = k.strip_prefix(&prefix) {
                    claims.push(ClaimCondition {
                        claim: claim.to_string(),
                        operator: op.clone(),
                        restricts: restricts(op, &values),
                        values,
                    });
                } else if k == "sts:rolesessionname" && rule.is_some_and(|r| r.claims.contains(&"sts:rolesessionname")) {
                    claims.push(ClaimCondition {
                        claim: k,
                        operator: op.clone(),
                        restricts: restricts(op, &values),
                        values,
                    });
                }
            }
        }
    }

    let accepted = |claim: &str| match rule {
        Some(r) => r.claims.contains(&claim),
        None => !APP_CLAIMS.contains(&claim),
    };
    let open_reason = if claims.iter().any(|c| c.restricts && accepted(&c.claim)) {
        None
    } else {
        Some(open_reason(&provider, rule, &claims, &accepted))
    };
    WebIdentityTrust { provider, provider_arn: arn.to_string(), claims, authorized_by_idp, open_reason }
}

fn open_reason(
    provider: &str,
    rule: Option<&ProviderRule>,
    claims: &[ClaimCondition],
    accepted: &dyn Fn(&str) -> bool,
) -> String {
    let relevant: Vec<&ClaimCondition> = claims.iter().filter(|c| accepted(&c.claim)).collect();
    let want = match rule {
        Some(r) => r.claims.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(" or "),
        None => "sub".to_string(),
    };
    if relevant.is_empty() {
        let only_aud = claims.iter().any(|c| c.claim == "aud");
        return if only_aud {
            format!("only the audience is checked — any {provider} identity can assume it (needs {want})")
        } else {
            format!("no condition on the subject — any {provider} identity can assume it (needs {want})")
        };
    }
    if relevant.iter().all(|c| parse_operator(&c.operator).2) {
        return format!("{} is checked with IfExists, which passes when the claim is missing", relevant[0].claim);
    }
    if relevant
        .iter()
        .any(|c| parse_operator(&c.operator).1 == "stringlike" && c.values.iter().any(|v| wildcard_only(v)))
    {
        return format!("{} condition is wildcard-only ({})", relevant[0].claim, relevant[0].values.join(", "));
    }
    format!("{} condition does not require a specific value ({})", relevant[0].claim, relevant[0].operator)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const GH: &str = "arn:aws:iam::111122223333:oidc-provider/token.actions.githubusercontent.com";

    fn policy(action: Value, federated: Value, condition: Value) -> String {
        json!({"Version": "2012-10-17", "Statement": [{
            "Effect": "Allow", "Action": action,
            "Principal": {"Federated": federated}, "Condition": condition
        }]})
        .to_string()
    }

    fn gh(condition: Value) -> Vec<WebIdentityTrust> {
        analyze(&policy(json!("sts:AssumeRoleWithWebIdentity"), json!(GH), condition))
    }

    fn open(r: &[WebIdentityTrust]) -> bool {
        assert_eq!(r.len(), 1, "{r:?}");
        r[0].open_reason.is_some()
    }

    #[test]
    fn aud_only_is_open() {
        let r = gh(json!({"StringEquals": {"token.actions.githubusercontent.com:aud": "sts.amazonaws.com"}}));
        assert!(open(&r));
        assert!(r[0].open_reason.as_deref().unwrap().contains("audience"));
    }

    #[test]
    fn no_condition_is_open() {
        assert!(open(&gh(json!({}))));
        let p = json!({"Statement": {"Effect": "Allow", "Action": "sts:AssumeRoleWithWebIdentity",
            "Principal": {"Federated": GH}}})
        .to_string();
        assert!(open(&analyze(&p)));
    }

    #[test]
    fn sub_restricted_is_ok() {
        let r = gh(json!({"StringEquals": {
            "token.actions.githubusercontent.com:aud": "sts.amazonaws.com",
            "token.actions.githubusercontent.com:sub": "repo:org/app:ref:refs/heads/main"}}));
        assert!(!open(&r));
        let r = gh(json!({"StringLike": {"token.actions.githubusercontent.com:sub": "repo:org/*"}}));
        assert!(!open(&r));
    }

    #[test]
    fn wildcard_only_is_open() {
        for v in ["*", "repo:*", "repo:*/*", "*:*", "repo:*:ref:refs/heads/main", "repo:*/app:*"] {
            let r = gh(json!({"StringLike": {"token.actions.githubusercontent.com:sub": v}}));
            assert!(open(&r), "{v}");
        }
        let r = gh(json!({"StringLike": {"token.actions.githubusercontent.com:sub": ["repo:org/a:*", "repo:*"]}}));
        assert!(open(&r), "one broad value in a list opens it");
    }

    #[test]
    fn a_star_under_string_equals_is_literal() {
        // Matches only the literal `repo:*`: the role is unusable, not open.
        let r = gh(json!({"StringEquals": {"token.actions.githubusercontent.com:sub": "repo:*"}}));
        assert!(!open(&r));
    }

    #[test]
    fn if_exists_does_not_count() {
        let r = gh(json!({"StringEqualsIfExists": {"token.actions.githubusercontent.com:sub": "repo:org/app:*"}}));
        assert!(open(&r));
        assert!(r[0].open_reason.as_deref().unwrap().contains("IfExists"));
        let r = gh(json!({"StringLikeIfExists": {"token.actions.githubusercontent.com:sub": "repo:org/app:*"}}));
        assert!(open(&r));
    }

    #[test]
    fn for_any_value_counts_for_all_values_does_not() {
        let key = "token.actions.githubusercontent.com:sub";
        let r = gh(json!({"ForAnyValue:StringLike": {key: ["repo:org/a:*", "repo:org/b:*"]}}));
        assert!(!open(&r));
        let r = gh(json!({"ForAnyValue:StringEqualsIfExists": {key: "repo:org/a:x"}}));
        assert!(open(&r));
        let r = gh(json!({"ForAllValues:StringEquals": {key: "repo:org/a:x"}}));
        assert!(open(&r));
    }

    #[test]
    fn negated_operators_do_not_restrict() {
        let r = gh(json!({"StringNotEquals": {"token.actions.githubusercontent.com:sub": "repo:evil/x"}}));
        assert!(open(&r));
    }

    #[test]
    fn job_workflow_ref_is_ok_for_github() {
        let r = gh(json!({"StringLike": {
            "token.actions.githubusercontent.com:job_workflow_ref": "org/shared/.github/workflows/deploy.yml@*"}}));
        assert!(!open(&r));
    }

    #[test]
    fn aud_suffices_for_cognito_vercel_pulumi() {
        let cog = policy(
            json!("sts:AssumeRoleWithWebIdentity"),
            json!("cognito-identity.amazonaws.com"),
            json!({"StringEquals": {"cognito-identity.amazonaws.com:aud": "us-east-1:pool-id"}}),
        );
        let r = analyze(&cog);
        assert!(!open(&r));
        assert_eq!(r[0].provider, "cognito-identity.amazonaws.com");
        for (iss, arn) in [
            ("oidc.vercel.com", "arn:aws:iam::1:oidc-provider/oidc.vercel.com"),
            ("api.pulumi.com/oidc", "arn:aws:iam::1:oidc-provider/api.pulumi.com/oidc"),
        ] {
            let p = policy(
                json!("sts:AssumeRoleWithWebIdentity"),
                json!(arn),
                json!({"StringEquals": {format!("{iss}:aud"): "team"}}),
            );
            assert!(!open(&analyze(&p)), "{iss}");
        }
    }

    #[test]
    fn cognito_wildcard_aud_is_open() {
        let p = policy(
            json!("sts:AssumeRoleWithWebIdentity"),
            json!("cognito-identity.amazonaws.com"),
            json!({"StringLike": {"cognito-identity.amazonaws.com:aud": "*"}}),
        );
        assert!(open(&analyze(&p)));
    }

    #[test]
    fn aud_is_not_enough_for_sub_providers() {
        for arn in [
            "arn:aws:iam::1:oidc-provider/gitlab.com",
            "arn:aws:iam::1:oidc-provider/app.terraform.io",
            "arn:aws:iam::1:oidc-provider/idp.example.com/tenant",
        ] {
            let iss = arn.split("oidc-provider/").nth(1).unwrap();
            let p = policy(
                json!("sts:AssumeRoleWithWebIdentity"),
                json!(arn),
                json!({"StringEquals": {format!("{iss}:aud"): "x"}}),
            );
            assert!(open(&analyze(&p)), "{iss}");
        }
    }

    #[test]
    fn unknown_provider_accepts_any_non_aud_claim() {
        let p = policy(
            json!("sts:AssumeRoleWithWebIdentity"),
            json!("arn:aws:iam::1:oidc-provider/idp.example.com"),
            json!({"StringEquals": {"idp.example.com:sub": "user-1"}}),
        );
        assert!(!open(&analyze(&p)));
        let p = policy(
            json!("sts:AssumeRoleWithWebIdentity"),
            json!("arn:aws:iam::1:oidc-provider/idp.example.com"),
            json!({"StringEquals": {"idp.example.com:groups": "admins"}}),
        );
        assert!(!open(&analyze(&p)));
    }

    #[test]
    fn arrays_everywhere() {
        let p = policy(
            json!(["sts:GetCallerIdentity", "sts:AssumeRoleWithWebIdentity"]),
            json!([GH, "arn:aws:iam::1:oidc-provider/gitlab.com"]),
            json!({"StringEquals": {
                "token.actions.githubusercontent.com:sub": ["repo:org/a:ref:refs/heads/main", "repo:org/b:ref:refs/heads/main"]}}),
        );
        let r = analyze(&p);
        assert_eq!(r.len(), 2);
        assert!(r[0].open_reason.is_none(), "GitHub is restricted");
        assert!(r[1].open_reason.is_some(), "GitLab has no conditions of its own");
    }

    #[test]
    fn action_wildcards_and_case() {
        let r = analyze(&policy(json!("sts:Assume*"), json!(GH), json!({})));
        assert_eq!(r.len(), 1);
        assert_eq!(analyze(&policy(json!("sts:assumerolewithwebidentity"), json!(GH), json!({}))).len(), 1);
        assert_eq!(analyze(&policy(json!("*"), json!(GH), json!({}))).len(), 1);
    }

    #[test]
    fn non_oidc_and_non_matching_statements_are_ignored() {
        // SAML federation.
        let saml = policy(
            json!("sts:AssumeRoleWithSAML"),
            json!("arn:aws:iam::1:saml-provider/Okta"),
            json!({}),
        );
        assert!(analyze(&saml).is_empty());
        // SAML principal even with the web-identity action: not an OIDC provider.
        let saml = policy(json!("sts:AssumeRoleWithWebIdentity"), json!("arn:aws:iam::1:saml-provider/Okta"), json!({}));
        assert!(analyze(&saml).is_empty());
        // Service and AWS principals.
        let svc = json!({"Statement": [{"Effect": "Allow", "Action": "sts:AssumeRole",
            "Principal": {"Service": "ec2.amazonaws.com"}}]})
        .to_string();
        assert!(analyze(&svc).is_empty());
        let acct = json!({"Statement": [{"Effect": "Allow", "Action": "sts:AssumeRoleWithWebIdentity",
            "Principal": {"AWS": "arn:aws:iam::1:root"}}]})
        .to_string();
        assert!(analyze(&acct).is_empty());
        // Deny, and the wrong action.
        let deny = json!({"Statement": [{"Effect": "Deny", "Action": "sts:AssumeRoleWithWebIdentity",
            "Principal": {"Federated": GH}}]})
        .to_string();
        assert!(analyze(&deny).is_empty());
        assert!(analyze(&policy(json!("sts:AssumeRole"), json!(GH), json!({}))).is_empty());
        // Garbage.
        assert!(analyze("not json").is_empty());
        assert!(analyze("{}").is_empty());
    }

    #[test]
    fn percent_encoded_documents_are_decoded() {
        let raw = policy(json!("sts:AssumeRoleWithWebIdentity"), json!(GH), json!({}));
        let enc: String = raw
            .bytes()
            .map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect();
        assert_eq!(analyze(&enc).len(), 1);
    }

    #[test]
    fn role_authorized_by_idp_is_collected_not_counted() {
        let r = gh(json!({"StringEquals": {
            "token.actions.githubusercontent.com:aud": "sts.amazonaws.com",
            "sts:RoleAuthorizedByIdp": "arn:aws:iam::1:role/x"}}));
        assert_eq!(r[0].authorized_by_idp.len(), 1);
        assert_eq!(r[0].authorized_by_idp[0].values, vec!["arn:aws:iam::1:role/x"]);
        assert!(open(&r), "still only the audience is checked");
    }

    #[test]
    fn azure_sentinel_needs_session_name() {
        let arn = "arn:aws:iam::1:oidc-provider/sts.windows.net/33e01921-4d64-4f8c-a055-5bdaffd5e33d";
        let open_p = policy(json!("sts:AssumeRoleWithWebIdentity"), json!(arn), json!({}));
        assert!(open(&analyze(&open_p)));
        let ok = policy(
            json!("sts:AssumeRoleWithWebIdentity"),
            json!(arn),
            json!({"StringEquals": {"sts:RoleSessionName": "MicrosoftSentinel_x"}}),
        );
        assert!(!open(&analyze(&ok)));
    }
}
