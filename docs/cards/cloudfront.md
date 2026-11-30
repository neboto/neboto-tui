# Amazon CloudFront

CloudFront is a content delivery network. It caches your content at edge locations close to viewers and fetches from your origins (S3, load balancers, custom servers) when it must.

## Key ideas

- **Distribution**: the unit you configure, with its domain names, origins and behaviors.
- **Behavior**: matches a path pattern and says which origin to use and how to cache, with policies attached.
- **Cache, origin request and response headers policy**: reusable settings that behaviors point to. AWS provides managed ones.
- **Origin access control (OAC)**: how CloudFront signs requests to a private origin such as an S3 bucket.
- **CloudFront Function and Lambda@Edge**: code that runs on viewer or origin requests and responses.
- **Invalidation**: a request to drop cached objects before they expire.

## In neboto

- **Distributions**: the pane has Overview, Origins, Behaviors, Errors, Restrictions, Invalidations, Tenants and Tags. Origins show the OAC and S3 buckets you can jump to. Behaviors show policies by name and the function associations, with a warning on signed-URL requirements. Invalidations lists the latest 20, and in-progress ones are flagged. Tenants is read only for multi-tenant distributions.
- **Functions**: Overview and Code, which shows the source (read when you open it). An unpublished function shows as pending.
- **Policies**: the three policy kinds with their full settings, and a warning on a wildcard CORS origin. AWS-managed policies are hidden by **a**.
- **OACs**: signing behavior and origin type.
- **m** charts the distribution from us-east-1, where CloudFront metrics live. Cache hit rate and origin latency need additional metrics turned on, and neboto says so when they are off.

## Learn more

- What is CloudFront: https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/Introduction.html
- Cache behaviors: https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/DownloadDistValuesCacheBehavior.html
- Restricting access to an S3 origin: https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/private-content-restricting-access-to-s3.html
- Invalidating files: https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/Invalidation.html
- CloudFront Functions: https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/cloudfront-functions.html
