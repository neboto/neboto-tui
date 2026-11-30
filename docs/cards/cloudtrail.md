# AWS CloudTrail

CloudTrail records the API calls made in your account: who did what, to which resource, from where, and when. Its event history answers "who changed this?" for roughly the last 90 days. Trails copy those events to S3 or CloudWatch Logs for longer keeping.

## Key ideas

- **Event**: one API call or console action. It names the caller, the event name, the source service and the resources involved.
- **Management event**: a control-plane call such as CreateBucket. Read calls (List, Describe, Get) are management events too and make up most of the volume.
- **Trail**: a configuration that delivers events to S3 and optionally CloudWatch Logs. It can cover one region or all of them.
- **Insights**: CloudTrail notices an unusual rate of write calls or errors and records an insight event with a start and an end.

## In neboto

- **Events**: the newest 500 events for the current query, found with LookupEvents. That API is slow (about 2 requests a second), so the cap stays. The tab strip says "newest 500 only" when it is hit, and a local search only covers those rows. **a** hides read-only events.
- **f** opens a server-side filter: one of event name, user, resource name, resource type, event source, access key or event ID, plus a time range from 1 hour to 90 days. CloudTrail takes only one attribute per call. On an event, **f** pivots: it pre-fills the filter from the row under the cursor, such as everything that user did.
- Event names must match exactly. Lambda's carry a version suffix, like ListFunctions20150331.
- **Trails**: logging on or off, delivery errors for each destination (a stopped trail is red, a failing delivery yellow) and event selectors. **t** tails the trail's CloudWatch Logs group in the trail's home region.
- **Insights**: unusual-activity events with the baseline and anomalous call rate. An empty tab usually means Insights is not turned on.

## Learn more

- What is CloudTrail: https://docs.aws.amazon.com/awscloudtrail/latest/userguide/cloudtrail-user-guide.html
- Event history: https://docs.aws.amazon.com/awscloudtrail/latest/userguide/view-cloudtrail-events.html
- Creating a trail: https://docs.aws.amazon.com/awscloudtrail/latest/userguide/cloudtrail-create-and-update-a-trail.html
- CloudTrail Insights: https://docs.aws.amazon.com/awscloudtrail/latest/userguide/logging-insights-events-with-cloudtrail.html
