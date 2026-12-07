# ACM certificates

AWS Certificate Manager provisions and manages TLS certificates for AWS services such as load balancers, CloudFront and API Gateway. A public certificate it issues renews itself as long as it is in use and its validation still works.

## Key ideas

- **Validation**: proof that you control the domain, by a DNS record (preferred) or by email.
- **Managed renewal**: ACM renews its own public certificates. Imported certificates are not renewed and must be replaced by hand.
- **Region**: a certificate is regional, and CloudFront needs its certificate in us-east-1.
- **In use**: the list of AWS resources a certificate is attached to. Certificates in use are the ones that can break something.

## In neboto

- The list state is the status and the time left. Issued certificates read green, then labelled "expires" with a 90-day or 30-day marker as the date nears, and "expired" after it. Pending validation, failed and revoked have their own states.
- The pane has Overview, Domains, Validation and Tags, fetched when you open it. Validation shows the DNS record to create and each domain's status.
- neboto only describes certificates. It never exports or reads a private key.

## Learn more

- What is ACM: https://docs.aws.amazon.com/acm/latest/userguide/acm-overview.html
- DNS validation: https://docs.aws.amazon.com/acm/latest/userguide/dns-validation.html
- Managed renewal: https://docs.aws.amazon.com/acm/latest/userguide/managed-renewal.html
- Importing certificates: https://docs.aws.amazon.com/acm/latest/userguide/import-certificate.html
