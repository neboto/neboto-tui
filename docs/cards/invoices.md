# AWS Invoices

AWS issues an invoice for each billing period, with the amounts, dates and the AWS entity that billed you. The Invoicing service lists these summaries and can give you a PDF of each.

## Key ideas

- **Invoice summary**: one invoice's id, billing period, amounts, issue and due dates, and the billing entity.
- **Billing entity**: the AWS company that issued the invoice, which depends on your region and account type.
- **Purchase order**: a reference number you attach to invoices for your own accounting.
- **Payer account**: the account that pays the bill. Member accounts of an organization are billed through it.

## In neboto

- One list of invoice summaries for the trailing twelve months, read as the paying account (us-east-1).
- Invoices have no paid or unpaid flag in the API, so rows carry no state. A due date alone cannot tell you whether it is overdue.
- **d** in the detail pane downloads the invoice PDF to the neboto cache folder and copies its path. This is the only thing here that writes a file, and it is local.
- Stored payment methods have no read API and are never shown.
- No metrics are charted for invoices.

## Learn more

- Viewing your bill: https://docs.aws.amazon.com/awsaccountbilling/latest/aboutv2/getting-viewing-bill.html
- Understanding your AWS bill: https://docs.aws.amazon.com/awsaccountbilling/latest/aboutv2/billing-what-is.html
- Using AWS Invoicing: https://docs.aws.amazon.com/awsaccountbilling/latest/aboutv2/manage-account-payment.html
