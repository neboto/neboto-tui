# AWS WAF

AWS WAF filters web requests before they reach CloudFront, an Application Load Balancer, API Gateway or other protected resources. A web ACL holds an ordered list of rules; each request meets the first rule that matches and gets its action.

## Key ideas

- **Web ACL**: the rule set attached to a resource, with a default action for requests no rule matches.
- **Rule group**: a reusable bundle of rules, yours or AWS managed.
- **IP set**: a list of addresses or ranges that rules can match.
- **Actions**: Allow, Block, Count (only record) or CAPTCHA and Challenge.
- **Scope**: Regional for load balancers and API Gateway, CloudFront for distributions, which lives in us-east-1.

## In neboto

- Three tabs: Web ACLs, IP Sets and Rule Groups, for one scope at a time. **t** switches between Regional and CloudFront.
- A Web ACL pane has Overview, Rules, Associated (the resources it protects), Logging, Traffic and Insights. Traffic (metric charts) and Insights (a summary of sampled requests) load when you open them.
- Rules are shown in evaluation order, so you can see which one decides the outcome.
- **m** opens metrics for an ACL: allowed, blocked, counted and other actions together.
- IP set and rule group panes show addresses and rules.

## Learn more

- What is AWS WAF: https://docs.aws.amazon.com/waf/latest/developerguide/waf-chapter.html
- Web ACLs: https://docs.aws.amazon.com/waf/latest/developerguide/web-acl.html
- Rule groups: https://docs.aws.amazon.com/waf/latest/developerguide/waf-rule-groups.html
- IP sets: https://docs.aws.amazon.com/waf/latest/developerguide/waf-ip-set-managing.html
- Monitoring with CloudWatch: https://docs.aws.amazon.com/waf/latest/developerguide/monitoring-cloudwatch.html
