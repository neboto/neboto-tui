# Amazon SES

Simple Email Service sends email for your apps. You verify who you send as (a domain or an address), tune how mail is signed and tracked, and watch bounces and complaints, because too many of them gets your sending paused.

## Key ideas

- **Identity**: a domain or email address you are allowed to send from. It must be verified first.
- **DKIM**: a signature on outgoing mail that receivers check against DNS records you publish.
- **Custom MAIL FROM**: your own domain in the bounce address, so SPF can align with your domain.
- **Configuration set**: a bundle of sending rules (TLS, tracking, reputation, suppression) and event destinations that you attach to messages.
- **Suppression list**: addresses SES will not send to because they bounced or complained.

## In neboto

- Three tabs: **Identities**, **Configuration Sets** and **Suppression List**.
- An identity pane shows Overview, DKIM, MAIL FROM and Tags. A verified identity reads verified, a pending one reads pending.
- A configuration set reads sending paused when sending is turned off. Its event destinations load when you open that section.
- Every suppression list row is flagged as a warning, because each address is one you cannot reach.
- The account's send quota and production access appear in each identity's Overview. An account with no identities does not show them.
- **m** charts account-wide send, bounce and complaint figures, with the bounce and complaint rates.
- Email is never sent.

## Learn more

- What is Amazon SES: https://docs.aws.amazon.com/ses/latest/dg/Welcome.html
- Verified identities: https://docs.aws.amazon.com/ses/latest/dg/verify-addresses-and-domains.html
- Easy DKIM: https://docs.aws.amazon.com/ses/latest/dg/send-email-authentication-dkim-easy.html
- Configuration sets: https://docs.aws.amazon.com/ses/latest/dg/using-configuration-sets.html
- Account-level suppression list: https://docs.aws.amazon.com/ses/latest/dg/sending-email-suppression-list.html
