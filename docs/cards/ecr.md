# Amazon ECR

Elastic Container Registry stores your container images. ECS, EKS and Lambda pull from it, and it can scan images for known vulnerabilities.

## Key ideas

- **Repository**: a named store for one application's images.
- **Image**: identified by a digest (sha256), and optionally by tags such as latest. Moving a tag leaves the old image untagged.
- **Image scanning**: checks an image for known CVEs, either on push or continuously.
- **Lifecycle policy**: rules that expire old or untagged images to control storage.

## In neboto

- **Repositories**: the pane has Overview, Images, Lifecycle and Tags. Images lists that repository's loaded images. Lifecycle is fetched when you open it.
- **Images**: every image across all repositories, newest push first. A row reads repo:tag, or repo@digest when untagged. A repository with a lot of images keeps only the newest 100, and says so.
- **Image pane**: Overview, Findings and Used By. Findings are the scan results for one image, fetched on first view. An image never scanned shows that, not an error. Used By shows which ECS tasks and task definitions use the image, taken from ECS data already loaded, and then the ECS and EKS clusters Amazon Inspector has seen running it, with running and stopped counts. That part needs Inspector's ECR scanning on.

## Learn more

- What is Amazon ECR: https://docs.aws.amazon.com/AmazonECR/latest/userguide/what-is-ecr.html
- Private repositories: https://docs.aws.amazon.com/AmazonECR/latest/userguide/Repositories.html
- Image scanning: https://docs.aws.amazon.com/AmazonECR/latest/userguide/image-scanning.html
- Lifecycle policies: https://docs.aws.amazon.com/AmazonECR/latest/userguide/LifecyclePolicies.html
